//! Machine configuration storage: one compare-and-swap row holding the whole
//! document. Validation, assembly from legacy sources and use-case policy stay
//! with the runtime service; this module only reads and writes the row.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::configuration::AppPreferences;
pub(crate) mod chat_budget;
pub(crate) mod model_settings;
pub(crate) mod original_operations;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod writer_tests;

pub async fn create_table(database: &Database) -> anyhow::Result<()> {
    let create = "create table if not exists machine_configuration(id integer primary key check(id=1),revision bigint not null check(revision>0),payload text not null)";
    {
        let pool = database.pool();
        sqlx::query(create).execute(pool).await?;
    }
    Ok(())
}

pub async fn exists(database: &Database) -> anyhow::Result<bool> {
    let query = "select exists(select 1 from machine_configuration where id=1)";
    Ok({
        let pool = database.pool();
        sqlx::query_scalar(query).fetch_one(pool).await?
    })
}

/// Bootstrap the single row. An existing row always wins: migration never
/// overwrites live configuration.
pub async fn insert_if_absent(database: &Database, payload: &str) -> anyhow::Result<()> {
    let query = "insert into machine_configuration(id,revision,payload) values(1,1,$1) on conflict(id) do nothing";
    {
        let pool = database.pool();
        sqlx::query(query).bind(payload).execute(pool).await?;
    }
    Ok(())
}

/// `(revision, payload)` of the single row.
pub async fn load(database: &Database) -> anyhow::Result<(i64, String)> {
    let query = "select revision,payload from machine_configuration where id=1";
    Ok({
        let pool = database.pool();
        sqlx::query_as(query).fetch_one(pool).await?
    })
}

/// Decode the single configuration document with its authoritative revision.
/// The API delegates here so admission and frontends read the same value.
pub async fn load_configuration(
    database: &Database,
) -> anyhow::Result<kanto_contracts::configuration::Configuration> {
    let (revision, payload) = load(database).await?;
    decode_configuration(revision, &payload)
}

/// Compatibility reads participate in the writer that will publish the CAS.
pub(crate) async fn load_configuration_in(
    tx: &mut Transaction<'_>,
) -> anyhow::Result<kanto_contracts::configuration::Configuration> {
    let (revision, payload) = load_in(tx).await?;
    decode_configuration(revision, &payload)
}

pub(crate) async fn load_in(tx: &mut Transaction<'_>) -> anyhow::Result<(i64, String)> {
    Ok(
        sqlx::query_as("select revision,payload from machine_configuration where id=1")
            .fetch_one(&mut **tx.transaction_mut())
            .await?,
    )
}

fn decode_configuration(
    revision: i64,
    payload: &str,
) -> anyhow::Result<kanto_contracts::configuration::Configuration> {
    anyhow::ensure!(
        payload.len() <= 1024 * 1024,
        "Configuration exceeds bounds."
    );
    let mut value: kanto_contracts::configuration::Configuration = serde_json::from_str(payload)?;
    value.revision = revision;
    value
        .machine_name
        .get_or_insert_with(crate::configuration::default_machine_name);
    Ok(value)
}

/// Stage the conditional publication in the ORIGINAL authority-held writer.
/// Only the domain decides validation/authority and commits the transaction.
pub(crate) async fn save_in(
    tx: &mut Transaction<'_>,
    revision: i64,
    payload: &str,
    expected: i64,
) -> anyhow::Result<u64> {
    Ok(sqlx::query(
        "update machine_configuration set revision=$1,payload=$2 where id=1 and revision=$3",
    )
    .bind(revision)
    .bind(payload)
    .bind(expected)
    .execute(&mut **tx.transaction_mut())
    .await?
    .rows_affected())
}

/// Low-level driver fixture setup only. No pool-CAS route in production.
#[cfg(any(test, feature = "test-support"))]
pub async fn save(
    database: &Database,
    revision: i64,
    payload: &str,
    expected: i64,
) -> anyhow::Result<u64> {
    let mut tx = database.write_transaction().await?;
    let changed = save_in(&mut tx, revision, payload, expected).await?;
    tx.commit().await?;
    Ok(changed)
}

pub async fn migrate_app_preferences(database: &Database) -> anyhow::Result<()> {
    let applied = {
        let pool = database.pool();
        sqlx::query_scalar::<_, bool>(
            "select exists(select 1 from canonical_schema_migrations where version=2)",
        )
        .fetch_one(pool)
        .await?
    };
    if applied {
        return Ok(());
    }
    let statement = {
        let _ = database.pool();
        "create table if not exists app_preferences (id integer primary key check(id=1), display_name text not null default '', custom_instructions text not null default '', composer_motion integer not null default 1, updated_at text not null default current_timestamp)"
    };
    let applied_at = crate::storage::unix_timestamp()? as i64;
    {
        let pool = database.pool();
        sqlx::query(statement).execute(pool).await?;
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values (2,'app_preferences',$1)")
                .bind(applied_at)
                .execute(pool)
                .await?;
    }
    Ok(())
}

pub async fn migrate_composer_stick_to_bottom(database: &Database) -> anyhow::Result<()> {
    let applied = {
        let pool = database.pool();
        sqlx::query_scalar::<_, bool>(
            "select exists(select 1 from canonical_schema_migrations where version=9)",
        )
        .fetch_one(pool)
        .await?
    };
    if applied {
        return Ok(());
    }
    let statement = {
        let _ = database.pool();
        "alter table app_preferences add column composer_stick_to_bottom integer not null default 0"
    };
    let applied_at = crate::storage::unix_timestamp()? as i64;
    let mut tx = database.write_transaction().await?;
    sqlx::query(statement)
        .execute(&mut **tx.transaction_mut())
        .await?;
    sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values (9,'composer_stick_to_bottom',$1)")
        .bind(applied_at)
        .execute(&mut **tx.transaction_mut())
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn migrate_subagent_preferences(database: &Database) -> anyhow::Result<()> {
    let applied = {
        let pool = database.pool();
        sqlx::query_scalar::<_, bool>(
            "select exists(select 1 from canonical_schema_migrations where version=10)",
        )
        .fetch_one(pool)
        .await?
    };
    if applied {
        return Ok(());
    }
    let statement = {
        let _ = database.pool();
        "alter table app_preferences add column subagents_enabled integer not null default 1"
    };
    let mut agents = crate::storage::db::queries::registry::list_agents(database).await?;
    if let Some(sisyphus) = agents
        .iter_mut()
        .find(|agent| agent.id == "coding" && agent.name == "Sisyphus" && agent.prompt.is_empty())
    {
        sisyphus.is_subagent = true;
        sisyphus.description =
            "Primary coding agent for implementation, review, and delegated work.".into();
        crate::storage::db::queries::registry::save_agent(database, sisyphus).await?;
    }

    // The backfill above is idempotent, so a crash before this point repeats it. The
    // column and its version record commit together.
    let applied_at = crate::storage::unix_timestamp()? as i64;
    let mut tx = database.write_transaction().await?;
    sqlx::query(statement)
        .execute(&mut **tx.transaction_mut())
        .await?;
    sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values (10,'subagent_preferences',$1)")
        .bind(applied_at)
        .execute(&mut **tx.transaction_mut())
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn load_app_preferences(database: &Database) -> anyhow::Result<AppPreferences> {
    let query = "select display_name,custom_instructions,composer_motion,composer_stick_to_bottom,subagents_enabled from app_preferences where id=1";
    let row: Option<(String, String, bool, bool, bool)> = {
        let pool = database.pool();
        sqlx::query_as(query).fetch_optional(pool).await?
    };
    Ok(row
        .map(
            |(
                display_name,
                custom_instructions,
                composer_motion,
                composer_stick_to_bottom,
                subagents_enabled,
            )| AppPreferences {
                display_name,
                custom_instructions,
                composer_motion,
                composer_stick_to_bottom,
                subagents_enabled,
                compaction: Default::default(),
                codemode: Default::default(),
                context: Default::default(),
                editor: Default::default(),
                search: Default::default(),
                instruction_bundles: Vec::new(),
                chat_budget: None,
                bots: Default::default(),
            },
        )
        .unwrap_or_default())
}

/// Skill enablement preferences (migration 12).

pub async fn migrate_skill_preferences(database: &Database) -> anyhow::Result<()> {
    let applied = {
        let pool = database.pool();
        sqlx::query_scalar::<_, bool>(
            "select exists(select 1 from canonical_schema_migrations where version=12)",
        )
        .fetch_one(pool)
        .await?
    };
    if applied {
        return Ok(());
    }
    let statement = {
        let _ = database.pool();
        "create table skill_preferences (skill_id text primary key,enabled integer not null,updated_at text not null default current_timestamp)"
    };
    let applied_at = crate::storage::unix_timestamp()? as i64;
    {
        let pool = database.pool();
        let mut transaction = pool.begin().await?;
        sqlx::query(statement).execute(&mut *transaction).await?;
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values (12,'skill_preferences',$1)")
                .bind(applied_at)
                .execute(&mut *transaction)
                .await?;
        transaction.commit().await?;
    }
    Ok(())
}
