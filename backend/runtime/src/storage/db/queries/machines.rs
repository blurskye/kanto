//! Machine enrollment storage: pairing invitations, paired device records and
//! the atomic first-owner-over-Iroh bootstrap. Pairing proof, principal checks
//! and device policy stay with the machines domain owner; this module only
//! performs explicit scoped reads/writes and returns typed records.

use crate::machines::{IrohDevice, IrohInvitation};
use crate::storage::db::Database;

type InvitationRow = (
    String,
    String,
    String,
    Option<String>,
    i64,
    Option<i64>,
    Option<String>,
    Option<String>,
    i64,
);
type DeviceRow = (
    String,
    String,
    String,
    String,
    String,
    bool,
    i64,
    i64,
    Option<i64>,
);

fn decode_invitation(row: InvitationRow) -> IrohInvitation {
    IrohInvitation {
        id: row.0,
        secret_hash: row.1,
        purpose: row.2,
        target_user_id: row.3,
        expires_at: row.4,
        consumed_at: row.5,
        consumed_by_endpoint_id: row.6,
        created_by_user_id: row.7,
        created_at: row.8,
    }
}

fn decode_device(row: DeviceRow) -> IrohDevice {
    IrohDevice {
        id: row.0,
        endpoint_id: row.1,
        user_id: row.2,
        device_name: row.3,
        auth_secret_hash: row.4,
        enabled: row.5,
        created_at: row.6,
        last_seen_at: row.7,
        revoked_at: row.8,
    }
}

/// Actual opaque device identity plus its canonical tombstoned epoch. Equal
/// final device bytes after disable/re-enable are not the captured authority.
/// Protected hash is comparison-only and never leaves this query in a result.
pub(crate) async fn device_epoch(
    tx: &mut crate::storage::db::Transaction<'_>,
    principal: &str,
    device: &str,
    endpoint: &str,
    secret_hash: &str,
) -> anyhow::Result<i64> {
    sqlx::query_scalar("select e.epoch from iroh_devices d join connector_authority_epochs e on e.kind='device' and e.id=d.id join users u on u.id=d.user_id where d.id=$1 and d.endpoint_id=$2 and d.auth_secret_hash=$3 and d.user_id=$4 and d.enabled=1 and d.revoked_at is null and u.enabled=1 and u.role='admin'")
        .bind(device).bind(endpoint).bind(secret_hash).bind(principal).fetch_optional(&mut **tx.transaction_mut()).await?
        .ok_or_else(|| anyhow::anyhow!("Paired device is unavailable."))
}

#[cfg(test)]
pub(crate) async fn fixture_device_enabled(database: &Database, device: &str, enabled: bool) {
    sqlx::query("update iroh_devices set enabled=$1 where id=$2")
        .bind(enabled)
        .bind(device)
        .execute(database.pool())
        .await
        .unwrap();
}

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    for sql in [
        "create table if not exists iroh_invitations (id text primary key, secret_hash text not null, purpose text not null, target_user_id text, expires_at bigint not null, consumed_at bigint, consumed_by_endpoint_id text, created_by_user_id text, created_at bigint not null)",
        "create table if not exists iroh_devices (id text primary key, endpoint_id text not null unique, user_id text not null, device_name text not null, auth_secret_hash text not null, enabled boolean not null default true, created_at bigint not null, last_seen_at bigint not null, revoked_at bigint)",
    ] {
        {
            let pool = database.pool();
                sqlx::query(sql).execute(pool).await?;
        }
    }
    Ok(())
}

pub async fn create_invitation(
    database: &Database,
    invitation: &IrohInvitation,
) -> anyhow::Result<()> {
    let sql = "insert into iroh_invitations (id,secret_hash,purpose,target_user_id,expires_at,consumed_at,consumed_by_endpoint_id,created_by_user_id,created_at) values ($1,$2,$3,$4,$5,$6,$7,$8,$9)";
    {
        let mut tx = database.write_transaction().await?;
        let pool = &mut **tx.transaction_mut();
        sqlx::query("delete from iroh_invitations where expires_at<=$1")
            .bind(invitation.created_at)
            .execute(&mut *pool)
            .await?;
        sqlx::query(sql)
            .bind(&invitation.id)
            .bind(&invitation.secret_hash)
            .bind(&invitation.purpose)
            .bind(&invitation.target_user_id)
            .bind(invitation.expires_at)
            .bind(invitation.consumed_at)
            .bind(&invitation.consumed_by_endpoint_id)
            .bind(&invitation.created_by_user_id)
            .bind(invitation.created_at)
            .execute(&mut *pool)
            .await?;
        tx.commit().await?;
    }
    Ok(())
}

pub async fn invitation(database: &Database, id: &str) -> anyhow::Result<Option<IrohInvitation>> {
    let sql = "select id,secret_hash,purpose,target_user_id,expires_at,consumed_at,consumed_by_endpoint_id,created_by_user_id,created_at from iroh_invitations where id=$1";
    let row: Option<InvitationRow> = {
        let pool = database.pool();
        sqlx::query_as(sql).bind(id).fetch_optional(pool).await?
    };
    Ok(row.map(decode_invitation))
}

/// Consume one pairing invitation and insert its device in a single transaction.
/// Returns the target user id; the domain re-authenticates the saved proof after
/// commit so a lost response can recover without reusing the invitation.
pub async fn consume_pairing_invitation(
    database: &Database,
    invitation_id: &str,
    invitation_secret_hash: &str,
    endpoint_id: &str,
    device_id: &str,
    device_name: &str,
    device_secret_hash: &str,
    now: i64,
) -> anyhow::Result<String> {
    let claim = "update iroh_invitations set consumed_at=$1,consumed_by_endpoint_id=$2 where id=$3 and secret_hash=$4 and purpose='pair_device' and consumed_at is null and expires_at>$1 and created_by_user_id=target_user_id and exists(select 1 from users where users.id=iroh_invitations.target_user_id and users.enabled=true and users.role='admin') returning target_user_id";
    // A fresh owner invitation authorizes replacing this endpoint's enrollment,
    // including when the client forgot its still-enabled proof.
    let insert = "insert into iroh_devices (id,endpoint_id,user_id,device_name,auth_secret_hash,enabled,created_at,last_seen_at,revoked_at) values ($1,$2,$3,$4,$5,true,$6,$6,null) on conflict(endpoint_id) do update set id=excluded.id,user_id=excluded.user_id,device_name=excluded.device_name,auth_secret_hash=excluded.auth_secret_hash,enabled=true,created_at=excluded.created_at,last_seen_at=excluded.last_seen_at,revoked_at=null";
    // Both engines execute exactly the same atomic claim/insert, not a check-then-insert race.
    macro_rules! enroll {
        ($pool:expr) => {{
            let mut tx = $pool.begin().await?;
            let user_id: String = sqlx::query_scalar(claim)
                .bind(now)
                .bind(endpoint_id)
                .bind(invitation_id)
                .bind(invitation_secret_hash)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| {
                    anyhow::anyhow!("Invitation is invalid, expired, used, or revoked.")
                })?;
            let enrolled = sqlx::query(insert)
                .bind(device_id)
                .bind(endpoint_id)
                .bind(&user_id)
                .bind(device_name)
                .bind(device_secret_hash)
                .bind(now)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            anyhow::ensure!(enrolled == 1, "This device is already paired.");
            tx.commit().await?;
            user_id
        }};
    }
    {
        let pool = database.pool();
        Ok(enroll!(pool))
    }
}

/// First-owner bootstrap over Iroh: one transaction consumes the invitation,
/// claims setup, creates the administrator and inserts the device.
pub async fn claim_initial_admin_via_iroh(
    database: &Database,
    invitation_id: &str,
    secret_hash: &str,
    endpoint_id: &str,
    device: &IrohDevice,
    username: &str,
    password_hash: &str,
    now: i64,
) -> anyhow::Result<()> {
    let invitation_claim = "update iroh_invitations set consumed_at=$1,consumed_by_endpoint_id=$2 where id=$3 and secret_hash=$4 and purpose='bootstrap_owner' and consumed_at is null and expires_at > $1";
    let device_insert = "insert into iroh_devices (id,endpoint_id,user_id,device_name,auth_secret_hash,enabled,created_at,last_seen_at,revoked_at) values ($1,$2,$3,$4,$5,true,$6,$6,null)";
    {
        let mut tx = database.write_transaction().await?;
        if sqlx::query(invitation_claim)
            .bind(now)
            .bind(endpoint_id)
            .bind(invitation_id)
            .bind(secret_hash)
            .execute(&mut **tx.transaction_mut())
            .await?
            .rows_affected()
            != 1
        {
            anyhow::bail!("the invitation is invalid, expired, or already used")
        }
        super::identity::create_first_owner_in(
            &mut tx,
            &device.user_id,
            username,
            Some(password_hash),
            now,
        )
        .await?;
        sqlx::query(device_insert)
            .bind(&device.id)
            .bind(&device.endpoint_id)
            .bind(&device.user_id)
            .bind(&device.device_name)
            .bind(&device.auth_secret_hash)
            .bind(now)
            .execute(&mut **tx.transaction_mut())
            .await?;
        tx.commit().await?;
    }
    Ok(())
}

pub async fn list_devices(database: &Database) -> anyhow::Result<Vec<IrohDevice>> {
    let sql = "select id,endpoint_id,user_id,device_name,auth_secret_hash,enabled,created_at,last_seen_at,revoked_at from iroh_devices order by created_at";
    let rows: Vec<DeviceRow> = {
        let pool = database.pool();
        sqlx::query_as(sql).fetch_all(pool).await?
    };
    Ok(rows.into_iter().map(decode_device).collect())
}

pub async fn device(database: &Database, id: &str) -> anyhow::Result<Option<IrohDevice>> {
    let sql = "select id,endpoint_id,user_id,device_name,auth_secret_hash,enabled,created_at,last_seen_at,revoked_at from iroh_devices where id=$1";
    let row: Option<DeviceRow> = {
        let pool = database.pool();
        sqlx::query_as(sql).bind(id).fetch_optional(pool).await?
    };
    Ok(row.map(decode_device))
}

pub async fn touch_device(database: &Database, id: &str, now: i64) -> anyhow::Result<()> {
    let sql = "update iroh_devices set last_seen_at=$1 where id=$2 and enabled=true";
    {
        let pool = database.pool();
        sqlx::query(sql).bind(now).bind(id).execute(pool).await?;
    }
    Ok(())
}

pub async fn revoke_device(database: &Database, id: &str, now: i64) -> anyhow::Result<bool> {
    let sql = "update iroh_devices set enabled=false,revoked_at=$1 where id=$2 and enabled=true";
    let affected = {
        let pool = database.pool();
        sqlx::query(sql)
            .bind(now)
            .bind(id)
            .execute(pool)
            .await?
            .rows_affected()
    };
    Ok(affected == 1)
}

/// Compare-and-swap the display name. Pairing proof columns are untouched.
pub async fn rename_device(
    database: &Database,
    user_id: &str,
    device_id: &str,
    expected: &str,
    name: &str,
) -> anyhow::Result<bool> {
    let sql = "update iroh_devices set device_name=$1 where id=$2 and user_id=$3 and device_name=$4 and enabled=true and revoked_at is null";
    let changed = {
        let pool = database.pool();
        sqlx::query(sql)
            .bind(name)
            .bind(device_id)
            .bind(user_id)
            .bind(expected)
            .execute(pool)
            .await?
            .rows_affected()
    };
    Ok(changed == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn database() -> Database {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::queries::identity::migrate(&database)
            .await
            .unwrap();
        crate::storage::db::queries::identity::create_initial_admin(
            &database, "owner-id", "owner", "hash", 1,
        )
        .await
        .unwrap();
        migrate(&database).await.unwrap();
        database
    }

    fn invitation() -> IrohInvitation {
        IrohInvitation {
            id: "invite_AAAAAAAAAAAAAAAAAAAAAA".into(),
            secret_hash: "invitation-hash".into(),
            purpose: "pair_device".into(),
            target_user_id: Some("owner-id".into()),
            expires_at: 100,
            consumed_at: None,
            consumed_by_endpoint_id: None,
            created_by_user_id: Some("owner-id".into()),
            created_at: 1,
        }
    }

    #[tokio::test]
    async fn first_owner_claim_refuses_the_exact_expiration_second_atomically() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::queries::identity::migrate(&database)
            .await
            .unwrap();
        migrate(&database).await.unwrap();
        let mut ticket = invitation();
        ticket.purpose = "bootstrap_owner".into();
        ticket.target_user_id = None;
        ticket.created_by_user_id = None;
        create_invitation(&database, &ticket).await.unwrap();
        let device = IrohDevice {
            id: "device".into(),
            endpoint_id: "endpoint".into(),
            user_id: "owner".into(),
            device_name: "Phone".into(),
            auth_secret_hash: "hash".into(),
            enabled: true,
            created_at: 100,
            last_seen_at: 100,
            revoked_at: None,
        };
        assert!(claim_initial_admin_via_iroh(
            &database,
            &ticket.id,
            &ticket.secret_hash,
            &device.endpoint_id,
            &device,
            "owner",
            "hash",
            100
        )
        .await
        .is_err());
        assert!(super::invitation(&database, &ticket.id)
            .await
            .unwrap()
            .unwrap()
            .consumed_at
            .is_none());
        assert!(list_devices(&database).await.unwrap().is_empty());
        let count: i64 = sqlx::query_scalar("select count(*) from users")
            .fetch_one(database.pool())
            .await
            .unwrap();
        assert_eq!(count, 0);
        claim_initial_admin_via_iroh(
            &database,
            &ticket.id,
            &ticket.secret_hash,
            &device.endpoint_id,
            &device,
            "owner",
            "hash",
            99,
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn pairing_invitation_is_consumed_once() {
        let database = database().await;
        create_invitation(&database, &invitation()).await.unwrap();
        let endpoint = "a".repeat(64);
        let user = consume_pairing_invitation(
            &database,
            &invitation().id,
            "invitation-hash",
            &endpoint,
            "dev_AAAAAAAAAAAAAAAAAAAAAA",
            "Phone",
            "device-hash",
            50,
        )
        .await
        .unwrap();
        assert_eq!(user, "owner-id");
        assert!(consume_pairing_invitation(
            &database,
            &invitation().id,
            "invitation-hash",
            &"b".repeat(64),
            "dev_BBBBBBBBBBBBBBBBBBBBBB",
            "Other",
            "other-device-hash",
            51,
        )
        .await
        .is_err());
        assert_eq!(list_devices(&database).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn rename_is_a_conditional_write() {
        let database = database().await;
        create_invitation(&database, &invitation()).await.unwrap();
        consume_pairing_invitation(
            &database,
            &invitation().id,
            "invitation-hash",
            &"a".repeat(64),
            "dev_AAAAAAAAAAAAAAAAAAAAAA",
            "Phone",
            "device-hash",
            50,
        )
        .await
        .unwrap();
        assert!(rename_device(
            &database,
            "owner-id",
            "dev_AAAAAAAAAAAAAAAAAAAAAA",
            "Phone",
            "My phone"
        )
        .await
        .unwrap());
        assert!(!rename_device(
            &database,
            "owner-id",
            "dev_AAAAAAAAAAAAAAAAAAAAAA",
            "Phone",
            "Stale"
        )
        .await
        .unwrap());
        assert!(!rename_device(
            &database,
            "other-id",
            "dev_AAAAAAAAAAAAAAAAAAAAAA",
            "My phone",
            "Foreign"
        )
        .await
        .unwrap());
    }

    #[tokio::test]
    async fn forgotten_device_can_pair_again_with_a_fresh_invitation() {
        let database = database().await;
        create_invitation(&database, &invitation()).await.unwrap();
        let endpoint = "a".repeat(64);
        consume_pairing_invitation(
            &database,
            &invitation().id,
            "invitation-hash",
            &endpoint,
            "dev_AAAAAAAAAAAAAAAAAAAAAA",
            "Phone",
            "device-hash",
            50,
        )
        .await
        .unwrap();
        let mut second = invitation();
        second.id = "invite_BBBBBBBBBBBBBBBBBBBBBB".into();
        second.secret_hash = "second-invitation-hash".into();
        create_invitation(&database, &second).await.unwrap();
        consume_pairing_invitation(
            &database,
            &second.id,
            "second-invitation-hash",
            &endpoint,
            "dev_CCCCCCCCCCCCCCCCCCCCCC",
            "Phone",
            "new-device-hash",
            60,
        )
        .await
        .unwrap();
        let devices = list_devices(&database).await.unwrap();
        assert_eq!(devices.len(), 1);
        assert!(devices[0].enabled);
        assert_eq!(devices[0].auth_secret_hash, "new-device-hash");
        assert!(device(&database, "dev_AAAAAAAAAAAAAAAAAAAAAA")
            .await
            .unwrap()
            .is_none());
    }
}
