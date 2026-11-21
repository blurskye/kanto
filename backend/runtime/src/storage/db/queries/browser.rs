//! Browser profile records: the owner's grant for each profile, and the downloads an
//! owner has not yet kept as attachments. The browser domain decides what a grant allows,
//! who may change it and what a save means; this module only reads and writes the rows.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::{
    browser::{
        valid_profile, BrowserDownloadState, BrowserGrant, BrowserProfiles, SavedBrowserProfile,
        DEFAULT_PROFILE,
    },
    events::{AppEvent, ChangeDomain},
};

pub(crate) async fn initialize_profiles(
    database: &Database,
    owner: &str,
    roots: impl FnOnce() -> anyhow::Result<Vec<String>>,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let exists: bool = sqlx::query_scalar(
        "select exists(select 1 from browser_profile_rosters where owner_id=$1)",
    )
    .bind(owner)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !exists {
        let mut ids: Vec<String> = sqlx::query_scalar("select profile from browser_profile_grants where owner_id=$1 union select profile from browser_downloads where owner_id=$1")
            .bind(owner).fetch_all(&mut **tx.transaction_mut()).await?;
        ids.extend(roots()?);
        ids.retain(|id| valid_profile(id) && id != DEFAULT_PROFILE);
        ids.sort();
        ids.dedup();
        if ids.is_empty() {
            ids.push("personal".to_owned());
        }
        for id in &ids {
            sqlx::query(
                "insert into browser_profiles(owner_id,id,name,state) values($1,$2,$2,'live')",
            )
            .bind(owner)
            .bind(id)
            .execute(&mut **tx.transaction_mut())
            .await?;
        }
        sqlx::query("insert into browser_profile_rosters(owner_id,revision,default_profile) values($1,0,$2)")
            .bind(owner).bind(&ids[0]).execute(&mut **tx.transaction_mut()).await?;
    }
    tx.commit().await
}

pub(crate) async fn profiles_in(
    tx: &mut Transaction<'_>,
    owner: &str,
) -> anyhow::Result<BrowserProfiles> {
    let (revision, default_profile, agent_profile): (i64, String, Option<String>) = sqlx::query_as(
        "select revision, default_profile, agent_profile from browser_profile_rosters where owner_id=$1",
    ).bind(owner).fetch_one(&mut **tx.transaction_mut()).await?;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "select id,name from browser_profiles where owner_id=$1 and state='live' order by id",
    )
    .bind(owner)
    .fetch_all(&mut **tx.transaction_mut())
    .await?;
    Ok(BrowserProfiles {
        revision: u64::try_from(revision)?,
        profiles: rows
            .into_iter()
            .map(|(id, name)| SavedBrowserProfile { id, name })
            .collect(),
        default_profile,
        agent_profile,
    })
}

pub(crate) async fn live_profile(
    database: &Database,
    owner: &str,
    id: &str,
) -> anyhow::Result<bool> {
    if id == DEFAULT_PROFILE {
        return Ok(true);
    }
    Ok(sqlx::query_scalar("select exists(select 1 from browser_profiles where owner_id=$1 and id=$2 and state='live')")
        .bind(owner).bind(id).fetch_one(database.pool()).await?)
}

pub(crate) async fn enabled_owner(tx: &mut Transaction<'_>, owner: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "select exists(select 1 from users where id=$1 and enabled=true and role='admin')",
    )
    .bind(owner)
    .fetch_one(&mut **tx.transaction_mut())
    .await?)
}

pub(crate) async fn edit_profile(
    tx: &mut Transaction<'_>,
    owner: &str,
    id: &str,
    name: &str,
    create: bool,
) -> anyhow::Result<bool> {
    let sql = if create {
        "insert into browser_profiles(owner_id,id,name,state) select $1,$2,$3,'live' where not exists(select 1 from browser_profiles where owner_id=$1 and state='live' and lower(name)=lower($3)) on conflict do nothing"
    } else {
        "update browser_profiles set name=$3 where owner_id=$1 and id=$2 and state='live' and not exists(select 1 from browser_profiles where owner_id=$1 and id<>$2 and state='live' and lower(name)=lower($3))"
    };
    Ok(sqlx::query(sql)
        .bind(owner)
        .bind(id)
        .bind(name)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected()
        == 1)
}

pub(crate) async fn mark_profile_deleting(
    tx: &mut Transaction<'_>,
    owner: &str,
    id: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "update browser_profiles set state='deleting' where owner_id=$1 and id=$2 and state='live'",
    )
    .bind(owner)
    .bind(id)
    .execute(&mut **tx.transaction_mut())
    .await?;
    sqlx::query("delete from browser_profile_grants where owner_id=$1 and profile=$2")
        .bind(owner)
        .bind(id)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(())
}

pub(crate) async fn deleting_profiles(
    database: &Database,
) -> anyhow::Result<Vec<(String, String)>> {
    Ok(
        sqlx::query_as("select owner_id,id from browser_profiles where state='deleting'")
            .fetch_all(database.pool())
            .await?,
    )
}

pub(crate) async fn finish_profile_delete(
    database: &Database,
    owner: &str,
    id: &str,
) -> anyhow::Result<()> {
    sqlx::query("update browser_profiles set state='deleted' where owner_id=$1 and id=$2 and state='deleting'")
        .bind(owner).bind(id).execute(database.pool()).await?;
    Ok(())
}

pub(crate) async fn save_choices(
    tx: &mut Transaction<'_>,
    owner: &str,
    roster: &BrowserProfiles,
) -> anyhow::Result<()> {
    sqlx::query("update browser_profile_rosters set revision=revision+1,default_profile=$2,agent_profile=$3 where owner_id=$1")
        .bind(owner).bind(&roster.default_profile).bind(&roster.agent_profile)
        .execute(&mut **tx.transaction_mut()).await?;
    tx.publish(
        owner,
        AppEvent::DataChanged {
            domain: ChangeDomain::All,
        },
    );
    Ok(())
}

/// The owner's grant for one profile. A missing row grants nothing.
pub async fn profile_grant(
    database: &Database,
    owner: &str,
    profile: &str,
) -> anyhow::Result<BrowserGrant> {
    let stored: Option<String> = sqlx::query_scalar(
        "select grant_level from browser_profile_grants where owner_id=$1 and profile=$2",
    )
    .bind(owner)
    .bind(profile)
    .fetch_optional(database.pool())
    .await?;
    grant_from(stored, profile)
}

/// The same grant, read inside the caller's write transaction.
pub async fn profile_grant_in(
    tx: &mut Transaction<'_>,
    owner: &str,
    profile: &str,
) -> anyhow::Result<BrowserGrant> {
    let stored: Option<String> = sqlx::query_scalar(
        "select grant_level from browser_profile_grants where owner_id=$1 and profile=$2",
    )
    .bind(owner)
    .bind(profile)
    .fetch_optional(&mut **tx.transaction_mut())
    .await?;
    grant_from(stored, profile)
}

/// Only the separate sandbox has implicit access.
fn grant_from(stored: Option<String>, profile: &str) -> anyhow::Result<BrowserGrant> {
    match stored {
        None if profile == DEFAULT_PROFILE => Ok(BrowserGrant::Full),
        None => Ok(BrowserGrant::None),
        Some(value) => BrowserGrant::parse(&value)
            .ok_or_else(|| anyhow::anyhow!("Stored browser grant is not recognized.")),
    }
}

pub async fn set_profile_grant(
    database: &Database,
    owner: &str,
    profile: &str,
    grant: BrowserGrant,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    sqlx::query(
        "insert into browser_profile_grants(owner_id,profile,grant_level,updated_at) values($1,$2,$3,$4)
         on conflict(owner_id,profile) do update set grant_level=excluded.grant_level,updated_at=excluded.updated_at",
    )
    .bind(owner)
    .bind(profile)
    .bind(grant.as_str())
    .bind(crate::storage::unix_timestamp()? as i64)
    .execute(&mut **tx.transaction_mut())
    .await?;
    tx.publish(
        owner,
        AppEvent::DataChanged {
            domain: ChangeDomain::All,
        },
    );
    tx.commit().await
}

/// One download record. `size` and `sha256` are set once the file is ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRecord {
    pub id: String,
    pub name: String,
    pub state: BrowserDownloadState,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub detail: Option<String>,
    pub attachment_id: Option<String>,
}

type DownloadRow = (
    String,
    String,
    String,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn record_from_row(row: DownloadRow) -> anyhow::Result<DownloadRecord> {
    let (id, name, state, size, sha256, detail, attachment_id) = row;
    let state = BrowserDownloadState::parse(&state)
        .ok_or_else(|| anyhow::anyhow!("Stored download state is not recognized."))?;
    let size = match size {
        Some(size) => Some(u64::try_from(size)?),
        None => None,
    };
    Ok(DownloadRecord {
        id,
        name,
        state,
        size,
        sha256,
        detail,
        attachment_id,
    })
}

/// Records a new download in progress. It is refused (false) when the owner already
/// holds `max` unsaved downloads for this profile. Failed and saved ones do not count.
#[allow(clippy::too_many_arguments)]
pub async fn insert_download_in(
    tx: &mut Transaction<'_>,
    owner: &str,
    profile: &str,
    id: &str,
    run: Option<&str>,
    name: &str,
    now: i64,
    max: i64,
) -> anyhow::Result<bool> {
    let inserted = sqlx::query("insert into browser_downloads(id,owner_id,profile,run_id,name,state,created_at,updated_at) select $1,$2,$3,$4,$5,'downloading',$6,$6 where (select count(*) from browser_downloads where owner_id=$2 and profile=$3 and state in ('downloading','ready'))<$7")
        .bind(id)
        .bind(owner)
        .bind(profile)
        .bind(run)
        .bind(name)
        .bind(now)
        .bind(max)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected();
    Ok(inserted == 1)
}

/// A download finished copying into the profile: downloading becomes ready.
pub async fn finish_download(
    database: &Database,
    owner: &str,
    profile: &str,
    id: &str,
    size: u64,
    sha256: &str,
    now: i64,
) -> anyhow::Result<bool> {
    let changed = sqlx::query("update browser_downloads set state='ready',size=$4,sha256=$5,updated_at=$6 where owner_id=$1 and profile=$2 and id=$3 and state='downloading'")
        .bind(owner)
        .bind(profile)
        .bind(id)
        .bind(size as i64)
        .bind(sha256)
        .bind(now)
        .execute(database.pool())
        .await?
        .rows_affected();
    Ok(changed == 1)
}

/// A download that did not finish: downloading becomes failed, with the reason kept.
pub async fn fail_download(
    database: &Database,
    owner: &str,
    profile: &str,
    id: &str,
    detail: &str,
    now: i64,
) -> anyhow::Result<bool> {
    let changed = sqlx::query("update browser_downloads set state='failed',detail=$4,updated_at=$5 where owner_id=$1 and profile=$2 and id=$3 and state='downloading'")
        .bind(owner)
        .bind(profile)
        .bind(id)
        .bind(detail)
        .bind(now)
        .execute(database.pool())
        .await?
        .rows_affected();
    Ok(changed == 1)
}

/// Fails every download of the profile still in progress. Used when the browser stops or
/// restarts, because a download in progress cannot be resumed.
pub async fn fail_downloads_in_progress(
    database: &Database,
    owner: &str,
    profile: &str,
    detail: &str,
    now: i64,
) -> anyhow::Result<u64> {
    Ok(sqlx::query("update browser_downloads set state='failed',detail=$3,updated_at=$4 where owner_id=$1 and profile=$2 and state='downloading'")
        .bind(owner)
        .bind(profile)
        .bind(detail)
        .bind(now)
        .execute(database.pool())
        .await?
        .rows_affected())
}

/// A restarted daemon cannot resume any browser download.
pub async fn fail_interrupted_downloads(database: &Database, detail: &str) -> anyhow::Result<()> {
    sqlx::query("update browser_downloads set state='failed',detail=$1,updated_at=$2 where state='downloading'")
        .bind(detail)
        .bind(crate::storage::unix_timestamp()? as i64)
        .execute(database.pool())
        .await?;
    Ok(())
}

pub async fn download(
    database: &Database,
    owner: &str,
    profile: &str,
    id: &str,
) -> anyhow::Result<Option<DownloadRecord>> {
    let row: Option<DownloadRow> = sqlx::query_as("select id,name,state,size,sha256,detail,attachment_id from browser_downloads where owner_id=$1 and profile=$2 and id=$3")
    .bind(owner)
    .bind(profile)
    .bind(id)
    .fetch_optional(database.pool())
    .await?;
    row.map(record_from_row).transpose()
}

/// The same record, read inside the caller's write transaction.
pub async fn download_in(
    tx: &mut Transaction<'_>,
    owner: &str,
    profile: &str,
    id: &str,
) -> anyhow::Result<Option<DownloadRecord>> {
    let row: Option<DownloadRow> = sqlx::query_as("select id,name,state,size,sha256,detail,attachment_id from browser_downloads where owner_id=$1 and profile=$2 and id=$3")
    .bind(owner)
    .bind(profile)
    .bind(id)
    .fetch_optional(&mut **tx.transaction_mut())
    .await?;
    row.map(record_from_row).transpose()
}

/// The profile's downloads: every unsaved one (downloading or ready) first, then at most
/// `limit` failed or saved ones. Each part is newest first. Unsaved downloads are capped by
/// the owner's slots, so a long run of failures cannot push a file the owner still holds
/// out of the list. One statement keeps both parts from one snapshot.
pub async fn list_downloads(
    database: &Database,
    owner: &str,
    profile: &str,
    limit: i64,
) -> anyhow::Result<Vec<DownloadRecord>> {
    let rows: Vec<DownloadRow> = sqlx::query_as(
        "select id,name,state,size,sha256,detail,attachment_id from browser_downloads
         where owner_id=$1 and profile=$2 and (
            state in ('downloading','ready')
            or id in (select id from browser_downloads where owner_id=$3 and profile=$4 and state in ('failed','saved') order by updated_at desc,id desc limit $5))
         order by state in ('failed','saved'),updated_at desc,id desc"
    )
    .bind(owner)
    .bind(profile)
    .bind(owner)
    .bind(profile)
    .bind(limit)
    .fetch_all(database.pool())
    .await?;
    rows.into_iter().map(record_from_row).collect()
}

/// Ready downloads of the profile, for the start-up sweep that keeps only their files.
pub async fn ready_download_ids(
    database: &Database,
    owner: &str,
    profile: &str,
) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "select id from browser_downloads where owner_id=$1 and profile=$2 and state='ready'",
    )
    .bind(owner)
    .bind(profile)
    .fetch_all(database.pool())
    .await?)
}

/// Maps a ready download to the attachment it was saved as. The caller commits this
/// with the attachment row, so a saved download always has its attachment.
pub async fn mark_download_saved_in(
    tx: &mut Transaction<'_>,
    owner: &str,
    profile: &str,
    id: &str,
    attachment_id: &str,
    now: i64,
) -> anyhow::Result<bool> {
    let changed = sqlx::query("update browser_downloads set state='saved',attachment_id=$4,detail=null,updated_at=$5 where owner_id=$1 and profile=$2 and id=$3 and state='ready'")
        .bind(owner)
        .bind(profile)
        .bind(id)
        .bind(attachment_id)
        .bind(now)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected();
    Ok(changed == 1)
}

/// Removes an unsaved download (ready or failed). Downloads in progress and saved
/// downloads are never removed here.
pub async fn delete_download(
    database: &Database,
    owner: &str,
    profile: &str,
    id: &str,
) -> anyhow::Result<bool> {
    let deleted = sqlx::query("delete from browser_downloads where owner_id=$1 and profile=$2 and id=$3 and state in ('ready','failed')")
        .bind(owner)
        .bind(profile)
        .bind(id)
        .execute(database.pool())
        .await?
        .rows_affected();
    Ok(deleted == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::queries::attachments::{insert_scoped_attachment_in, BlobPointer};
    use kanto_contracts::attachments::{Attachment, StoredAttachment};

    async fn database() -> Database {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::migrations::canonical::migrate(&database)
            .await
            .unwrap();
        database
    }

    #[tokio::test]
    async fn imported_profile_ids_and_grants_survive_reinitialization() {
        let db = database().await;
        set_profile_grant(&db, "owner", "work", BrowserGrant::ReadOnly)
            .await
            .unwrap();
        assert!(start(&db, "owner", "older", &id(1), 8).await);
        initialize_profiles(&db, "owner", || Ok(vec!["local".into()]))
            .await
            .unwrap();
        initialize_profiles(&db, "owner", || panic!("already imported"))
            .await
            .unwrap();
        let mut tx = db.transaction().await.unwrap();
        let roster = profiles_in(&mut tx, "owner").await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            roster
                .profiles
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["local", "older", "work"]
        );
        assert_eq!(
            profile_grant(&db, "owner", "work").await.unwrap(),
            BrowserGrant::ReadOnly
        );
        assert!(download(&db, "owner", "older", &id(1))
            .await
            .unwrap()
            .is_some());
    }

    /// Starts one download, as the runtime does when the browser reports it.
    async fn start(database: &Database, owner: &str, profile: &str, id: &str, max: i64) -> bool {
        let mut tx = database.write_transaction().await.unwrap();
        let started = insert_download_in(&mut tx, owner, profile, id, None, "file.bin", 1, max)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        started
    }

    fn id(index: u32) -> String {
        format!("dl_{index:032x}")
    }

    #[tokio::test]
    async fn unsaved_downloads_are_capped_per_owner_and_profile() {
        let database = database().await;
        for index in 0..8 {
            assert!(start(&database, "a", "sandbox", &id(index), 8).await);
        }
        assert!(!start(&database, "a", "sandbox", &id(8), 8).await);
        assert!(start(&database, "a", "work", &id(8), 8).await);
        assert!(start(&database, "b", "sandbox", &id(9), 8).await);
        // A failed download no longer occupies a slot.
        assert!(
            fail_download(&database, "a", "sandbox", &id(0), "stopped", 2)
                .await
                .unwrap()
        );
        assert!(start(&database, "a", "sandbox", &id(10), 8).await);
    }

    #[tokio::test]
    async fn only_unsaved_finished_downloads_can_be_deleted() {
        let database = database().await;
        assert!(start(&database, "a", "sandbox", &id(1), 8).await);
        assert!(!delete_download(&database, "a", "sandbox", &id(1))
            .await
            .unwrap());
        assert!(
            finish_download(&database, "a", "sandbox", &id(1), 4, &"ab".repeat(32), 2)
                .await
                .unwrap()
        );
        assert!(!delete_download(&database, "b", "sandbox", &id(1))
            .await
            .unwrap());
        assert!(delete_download(&database, "a", "sandbox", &id(1))
            .await
            .unwrap());
        assert!(download(&database, "a", "sandbox", &id(1))
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn a_saved_download_maps_to_exactly_one_attachment() {
        let database = database().await;
        assert!(start(&database, "a", "sandbox", &id(2), 8).await);
        assert!(
            finish_download(&database, "a", "sandbox", &id(2), 4, &"ab".repeat(32), 2)
                .await
                .unwrap()
        );
        let attachment = Attachment {
            file: StoredAttachment {
                id: "att_saved".into(),
                name: "file.bin".into(),
                content_type: "application/octet-stream".into(),
                size: 4,
            },
            project_directory_id: "dir-a".into(),
            chat_id: None,
            sha256: "ab".repeat(32),
            retired: false,
        };
        let mut tx = database.write_transaction().await.unwrap();
        insert_scoped_attachment_in(
            &mut tx,
            "a",
            &attachment,
            BlobPointer {
                backend_id: "",
                object_key: "",
                stored_size: 0,
            },
            None,
        )
        .await
        .unwrap();
        assert!(
            mark_download_saved_in(&mut tx, "a", "sandbox", &id(2), "att_saved", 3)
                .await
                .unwrap()
        );
        assert!(
            !mark_download_saved_in(&mut tx, "a", "sandbox", &id(2), "att_saved", 4)
                .await
                .unwrap()
        );
        tx.commit().await.unwrap();
        let saved = download(&database, "a", "sandbox", &id(2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.state, BrowserDownloadState::Saved);
        assert_eq!(saved.attachment_id.as_deref(), Some("att_saved"));
    }

    #[tokio::test]
    async fn listing_puts_unsaved_downloads_first_and_is_bounded() {
        let database = database().await;
        for index in 0..70 {
            assert!(start(&database, "a", "sandbox", &id(index), 8).await);
            // Each failure is later than the last, so recency order is exact.
            fail_download(
                &database,
                "a",
                "sandbox",
                &id(index),
                "stopped",
                2 + i64::from(index),
            )
            .await
            .unwrap();
        }
        let listed = list_downloads(&database, "a", "sandbox", 64).await.unwrap();
        assert_eq!(listed.len(), 64);
        assert_eq!(listed[0].id, id(69));
        assert_eq!(listed[63].id, id(6));
        assert!(listed
            .iter()
            .all(|record| record.state == BrowserDownloadState::Failed));
    }

    #[tokio::test]
    async fn a_ready_download_stays_listed_ahead_of_newer_failures() {
        let database = database().await;
        assert!(start(&database, "a", "sandbox", &id(100), 8).await);
        assert!(
            finish_download(&database, "a", "sandbox", &id(100), 4, &"ab".repeat(32), 2)
                .await
                .unwrap()
        );
        for index in 0..70 {
            assert!(start(&database, "a", "sandbox", &id(index), 8).await);
            fail_download(
                &database,
                "a",
                "sandbox",
                &id(index),
                "stopped",
                3 + i64::from(index),
            )
            .await
            .unwrap();
        }
        let listed = list_downloads(&database, "a", "sandbox", 64).await.unwrap();
        assert_eq!(listed.len(), 65);
        assert_eq!(listed[0].id, id(100));
        assert_eq!(listed[0].state, BrowserDownloadState::Ready);
        assert_eq!(listed[64].id, id(6));
    }

    #[tokio::test]
    async fn a_grant_read_in_the_writer_is_the_stored_grant() {
        let database = database().await;
        set_profile_grant(&database, "a", "work", BrowserGrant::ReadOnly)
            .await
            .unwrap();
        let mut tx = database.write_transaction().await.unwrap();
        assert_eq!(
            profile_grant_in(&mut tx, "a", "work").await.unwrap(),
            BrowserGrant::ReadOnly
        );
        assert_eq!(
            profile_grant_in(&mut tx, "a", "other").await.unwrap(),
            BrowserGrant::None
        );
        assert_eq!(
            profile_grant_in(&mut tx, "b", "work").await.unwrap(),
            BrowserGrant::None
        );
        assert_eq!(
            profile_grant_in(&mut tx, "a", DEFAULT_PROFILE)
                .await
                .unwrap(),
            BrowserGrant::Full
        );
        tx.commit().await.unwrap();
    }
}
