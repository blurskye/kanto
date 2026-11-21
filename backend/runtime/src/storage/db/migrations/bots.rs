//! Bot identity and thread schema. Installed records gain a revision in place.
use crate::storage::db::{migrations, Database};

const VERSION: i64 = 71015101;
const NAME: &str = "bot_revisions";

pub(crate) async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    sqlx::query("create table if not exists bots (id text primary key, principal_id text not null, name text not null, icon text not null, instructions text not null default '', agent_id text not null, provider text not null default '', model text not null default '', thinking_variant text not null default '', engine text not null default '{\"kind\":\"host\"}', ask_first text not null default '[]', projects_json text not null default '{\"some\":[]}', created_at integer not null, revision integer not null default 1 check(revision>0), secrets text not null default '[]', avatar_seed text not null default '')")
        .execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("create index if not exists bots_principal_idx on bots(principal_id, created_at)")
        .execute(&mut **tx.transaction_mut())
        .await?;
    // Installed tables keep the old machine column, which nothing read. Its
    // connector authority trigger names that column and blocks the drop, so the
    // trigger goes first; connectors.rs recreates it over the engine column.
    let has_machine: bool = sqlx::query_scalar(
        "select exists(select 1 from pragma_table_info('bots') where name='machine')",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    let has_old_policy: bool = sqlx::query_scalar(
        "select exists(select 1 from pragma_table_info('bots') where name='approval_policy')",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if has_machine || has_old_policy {
        sqlx::query("drop trigger if exists connector_epoch_bot_update")
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    migrations::bookkeeping::drop_column(
        &mut tx,
        "bots",
        "machine",
        "alter table bots drop column machine",
    )
    .await?;
    migrations::bookkeeping::add_column(
        &mut tx,
        "bots",
        "engine",
        "alter table bots add column engine text not null default '{\"kind\":\"host\"}'",
    )
    .await?;
    // Bots saved before project grants have no grants: they reach no project.
    migrations::bookkeeping::add_column(
        &mut tx,
        "bots",
        "projects_json",
        r#"alter table bots add column projects_json text not null default '{"some":[]}'"#,
    )
    .await?;
    if has_old_policy {
        sqlx::query("alter table bots add column ask_first text not null default '[]'")
            .execute(&mut **tx.transaction_mut())
            .await?;
        sqlx::query(
            r#"update bots set ask_first=(
            select json_group_array(scope) from (
                select 'commands' as scope
                union all
                select 'project:*' where json_type(projects_json,'$.all')='object'
                union all
                select 'project:' || json_extract(value,'$.project_id')
                from json_each(projects_json,'$.some')
                where json_type(value,'$.project_id')='text'
            )
        ) where approval_policy is not 'auto'"#,
        )
        .execute(&mut **tx.transaction_mut())
        .await?;
        sqlx::query("alter table bots drop column approval_policy")
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    // Each copy a bot made, with the folder identity its runs are checked against.
    sqlx::query("create table if not exists bot_project_copies (bot_id text not null references bots(id) on delete cascade, project_id text not null, principal_id text not null, path text not null, device text not null, inode text not null, primary key(bot_id, project_id))")
        .execute(&mut **tx.transaction_mut())
        .await?;
    let threads_applied: bool = sqlx::query_scalar(
        "select exists(select 1 from canonical_schema_migrations where version=15)",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !threads_applied {
        migrations::record_in(&mut tx, 15, "bot_threads").await?;
    }
    // A chat holds an ordered list of bots; the first leads. Installed chats keep the
    // one bot they had, in first place, and the old column goes. Its memory triggers
    // name the column, so they go first; memory.rs recreates them over this table.
    sqlx::query("create table if not exists chat_bots (chat_id integer not null references chats(id) on delete cascade, bot_id text not null references bots(id) on delete cascade, position integer not null, primary key(chat_id, bot_id))")
        .execute(&mut **tx.transaction_mut())
        .await?;
    sqlx::query("create index if not exists chat_bots_bot_idx on chat_bots(bot_id)")
        .execute(&mut **tx.transaction_mut())
        .await?;
    // Bots that still owe a reply to a message that mentioned several of them. Each row
    // waits for the run named in `after_run_id` to finish, then becomes the next turn.
    sqlx::query("create table if not exists chat_bot_turns (id integer primary key autoincrement, chat_id integer not null references chats(id) on delete cascade, bot_id text not null references bots(id) on delete cascade, after_run_id text not null)")
        .execute(&mut **tx.transaction_mut())
        .await?;
    sqlx::query(
        "create index if not exists chat_bot_turns_chat_idx on chat_bot_turns(chat_id, id)",
    )
    .execute(&mut **tx.transaction_mut())
    .await?;
    let has_chat_bot: bool = sqlx::query_scalar(
        "select exists(select 1 from pragma_table_info('chats') where name='bot_id')",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if has_chat_bot {
        sqlx::query("insert or ignore into chat_bots(chat_id,bot_id,position) select id,bot_id,0 from chats where bot_id is not null and exists(select 1 from bots where bots.id=chats.bot_id)")
            .execute(&mut **tx.transaction_mut())
            .await?;
        for drop in [
            "drop trigger if exists memory_original_chat_update",
            "drop trigger if exists memory_original_bot_update",
            "drop trigger if exists memory_original_bot_delete",
        ] {
            sqlx::query(drop)
                .execute(&mut **tx.transaction_mut())
                .await?;
        }
        migrations::bookkeeping::drop_column(
            &mut tx,
            "chats",
            "bot_id",
            "alter table chats drop column bot_id",
        )
        .await?;
    }
    let recorded: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=$1")
            .bind(VERSION)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    if let Some(name) = recorded {
        anyhow::ensure!(name == NAME, "Bot revision migration identity conflict.");
    } else {
        let has_revision: bool = sqlx::query_scalar(
            "select exists(select 1 from pragma_table_info('bots') where name='revision')",
        )
        .fetch_one(&mut **tx.transaction_mut())
        .await?;
        if !has_revision {
            sqlx::query(
                "alter table bots add column revision integer not null default 1 check(revision>0)",
            )
            .execute(&mut **tx.transaction_mut())
            .await?;
        }
        migrations::record_in(&mut tx, VERSION, NAME).await?;
    }
    super::bookkeeping::add_column(
        &mut tx,
        "bots",
        "secrets",
        "alter table bots add column secrets text not null default '[]'",
    )
    .await?;
    // Bots saved before generated faces have no seed; they draw from their id until edited.
    super::bookkeeping::add_column(
        &mut tx,
        "bots",
        "avatar_seed",
        "alter table bots add column avatar_seed text not null default ''",
    )
    .await?;
    // Old bots keep their provider/model pins; a missing exact selection stays null.
    migrations::bookkeeping::add_column(
        &mut tx,
        "bots",
        "model_selection",
        "alter table bots add column model_selection text",
    )
    .await?;
    let selection_migration: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=71015102")
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    if let Some(name) = selection_migration {
        anyhow::ensure!(
            name == "bot_model_selection",
            "Bot model migration identity conflict."
        );
    } else {
        migrations::record_in(&mut tx, 71015102, "bot_model_selection").await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::queries::bots;
    use kanto_contracts::bots::EngineConfig;

    #[tokio::test]
    async fn revision_migration_preserves_installed_bots_and_threads() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        for sql in [
            "create table canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)",
            "insert into canonical_schema_migrations values(15,'bot_threads',1)",
            "create table bots(id text primary key,principal_id text not null,name text not null,icon text not null,instructions text not null,agent_id text not null,provider text not null,model text not null,thinking_variant text not null,machine text not null,approval_policy text not null,created_at integer not null)",
            "create table chats(id integer primary key,bot_id text references bots(id) on delete set null)",
            "insert into bots values('retained','owner','Retained bot','agent','Keep these instructions','saved-agent','p','m','High','paired','auto',123)",
            "insert into chats values(7,'retained')",
        ] {
            sqlx::query(sql).execute(database.pool()).await.unwrap();
        }
        migrate(&database).await.unwrap();
        let retained = bots::by_id(&database, "owner", "retained")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.name, "Retained bot");
        assert_eq!(retained.instructions, "Keep these instructions");
        assert_eq!(retained.agent_id, "saved-agent");
        assert_eq!(retained.provider, "p");
        assert_eq!(retained.model, "m");
        assert_eq!(retained.thinking_variant, "High");
        assert_eq!(retained.engine, EngineConfig::Host);
        assert!(retained.ask_first.is_empty());
        let machine_left: bool = sqlx::query_scalar(
            "select exists(select 1 from pragma_table_info('bots') where name='machine')",
        )
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert!(!machine_left, "the old machine column is dropped");
        assert_eq!(retained.created_at, 123);
        assert_eq!(retained.revision, 1);
        assert_eq!(
            bots::for_chat(&database, 7).await.unwrap(),
            Some(retained.clone())
        );
        migrate(&database).await.unwrap();
        assert_eq!(
            bots::list(&database, "owner").await.unwrap(),
            vec![retained]
        );
    }

    #[tokio::test]
    async fn a_table_with_grants_but_no_engine_or_secrets_keeps_its_grants() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        for sql in [
            "create table canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)",
            "insert into canonical_schema_migrations values(15,'bot_threads',1)",
            "create table bots(id text primary key,principal_id text not null,name text not null,icon text not null,instructions text not null,agent_id text not null,provider text not null,model text not null,thinking_variant text not null,machine text not null,approval_policy text not null,projects_json text not null default '{\"some\":[]}',created_at integer not null,revision integer not null default 1)",
            "create table chats(id integer primary key,bot_id text references bots(id) on delete set null)",
            "insert into bots values('granted','owner','Granted','agent','','saved-agent','p','m','','','ask','{\"all\":{\"copy\":true}}',5,3)",
        ] {
            sqlx::query(sql).execute(database.pool()).await.unwrap();
        }
        migrate(&database).await.unwrap();
        let granted = bots::by_id(&database, "owner", "granted")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            granted.projects,
            kanto_contracts::bots::BotProjects::All { copy: true }
        );
        assert_eq!(granted.engine, EngineConfig::Host);
        assert!(granted.secrets.is_empty());
        assert_eq!(granted.revision, 3);
    }
}
