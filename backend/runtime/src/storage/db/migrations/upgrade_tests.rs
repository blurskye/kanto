use super::canonical::migrate;
use crate::storage::db::{queries, Database};

#[tokio::test]
async fn retry_session_upgrade_keeps_existing_protected_binding() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    crate::storage::db::test_support::seed_chat(&db, 1).await;
    queries::runs::fixture::insert_agent_run(&db, "old", 1, "{}")
        .await
        .unwrap();
    sqlx::raw_sql("drop table retired_provider_sessions;
        delete from canonical_schema_migrations where version=71020070;
        insert into provider_sessions(chat_id,principal_id,provider_id,account_id,model_id,compatibility,session_id,run_id,state,last_message)
        values(1,'owner','claude','account','model','exact','kept','old','ready',9);")
        .execute(db.pool()).await.unwrap();
    for _ in 0..2 {
        migrate(&db).await.unwrap();
        let retained: (String, String, i64) = sqlx::query_as(
            "select session_id,state,last_message from provider_sessions where chat_id=1",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(retained, ("kept".into(), "ready".into(), 9));
        assert!(queries::runs::provider_sessions::all_sessions(&db)
            .await
            .unwrap()
            .contains(&retained.0));
    }
}

#[tokio::test]
async fn browser_roster_upgrade_preserves_grant_and_ready_download_identity() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::raw_sql(
        "drop table browser_profiles;
         drop table browser_profile_rosters;
         delete from canonical_schema_migrations where version=71020072;
         insert into browser_profile_grants(owner_id,profile,grant_level,updated_at)
             values('owner-a','agent','read_only',17);
         insert into browser_downloads(id,owner_id,profile,name,state,size,created_at,updated_at)
             values('ready','owner-b','default','report.txt','ready',4,18,19);",
    )
    .execute(database.pool())
    .await
    .unwrap();

    for _ in 0..2 {
        super::browser::migrate(&database).await.unwrap();
        let grant: (String, String, String) =
            sqlx::query_as("select owner_id,profile,grant_level from browser_profile_grants")
                .fetch_one(database.pool())
                .await
                .unwrap();
        let download: (String, String, String) =
            sqlx::query_as("select owner_id,profile,state from browser_downloads where id='ready'")
                .fetch_one(database.pool())
                .await
                .unwrap();
        assert_eq!(
            grant,
            ("owner-a".into(), "agent".into(), "read_only".into())
        );
        assert_eq!(
            download,
            ("owner-b".into(), "default".into(), "ready".into())
        );
    }
}

#[tokio::test]
async fn project_visibility_upgrade_keeps_chat_and_file_references() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::raw_sql(
        "alter table projects drop column forgotten;
         alter table workspaces drop column forgotten;
         insert into projects(id,title) values(5,'Kept project');
         insert into workspaces(id,principal_id,label,path,device,inode)
             values('directory','owner','Kept directory','/tmp/kept','1','2');
         insert into project_directories(principal_id,project_id,directory_id)
             values('owner',5,'directory');
         insert into chats(id,title,project_id) values(7,'Kept chat',5);
         insert into attachments(id,name,content_type,original_size,compressed_data)
             values('file','file.txt','text/plain',2,x'6869');
         insert into attachment_scopes(id,principal_id,workspace_id,chat_id,sha256)
             values('file','owner','directory',7,'stored-hash');",
    )
    .execute(database.pool())
    .await
    .unwrap();

    for _ in 0..2 {
        migrate(&database).await.unwrap();
        let retained: (bool, bool, i64, String, Vec<u8>) = sqlx::query_as(
            "select p.forgotten,w.forgotten,c.project_id,s.workspace_id,a.compressed_data
             from projects p join chats c on c.project_id=p.id
             join project_directories d on d.project_id=p.id
             join workspaces w on w.id=d.directory_id
             join attachment_scopes s on s.chat_id=c.id and s.workspace_id=w.id
             join attachments a on a.id=s.id where c.id=7 and a.id='file'",
        )
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert_eq!(
            retained,
            (false, false, 5, "directory".into(), b"hi".to_vec())
        );
    }
}

#[tokio::test]
async fn account_model_settings_upgrade_preserves_explicit_empty_overrides() {
    use kanto_contracts::providers::model_settings::{ModelSettings, ModelSettingsTarget};

    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("drop table provider_model_defaults")
        .execute(database.pool())
        .await
        .unwrap();
    let payload = r#"{"model_default":{},"chats":{"7":{}}}"#;
    sqlx::query("insert into model_settings values('owner','provider','account','model',3,$1)")
        .bind(payload)
        .execute(database.pool())
        .await
        .unwrap();

    let target = ModelSettingsTarget {
        provider_id: "provider".into(),
        account_id: "account".into(),
        model_id: "model".into(),
        catalog_revision: 1,
        chat_id: Some(7),
    };
    let account = ModelSettings {
        max_output_tokens: Some(100),
        ..ModelSettings::default()
    };
    for _ in 0..2 {
        super::model_settings::migrate(&database).await.unwrap();
        let (revision, mut settings) =
            queries::configuration::model_settings::load(&database, "owner", &target)
                .await
                .unwrap();
        assert_eq!(revision, 3);
        assert!(settings.has_override());
        assert_eq!(settings.effective_model(&account), ModelSettings::default());

        // A nonempty model default must not mask loss of the separate chat reset.
        settings.model_default.max_output_tokens = Some(64);
        assert_eq!(
            settings.effective_with(None, &account).max_output_tokens,
            Some(64)
        );
        assert_eq!(
            settings.effective_with(Some(7), &account),
            ModelSettings::default()
        );
    }
    let stored: String = sqlx::query_scalar("select payload from model_settings")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(stored, payload);
}

#[tokio::test]
async fn chat_seen_upgrade_leaves_existing_history_seen() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::raw_sql(
        "drop table chat_seen;
         insert into chats(id,title) values(1,'Old chat');
         insert into messages(id,chat_id,role,content) values(1,1,'assistant','Old answer');",
    )
    .execute(database.pool())
    .await
    .unwrap();

    migrate(&database).await.unwrap();
    let chats = queries::conversations::sidebar::list_chats_for(&database, Some("owner"))
        .await
        .unwrap();
    assert_eq!(chats[0].last_message_id, Some(1));
    assert_eq!(chats[0].seen_through, None);
}

#[tokio::test]
async fn terminal_message_link_renames_the_old_column_and_preserves_its_message() {
    let fixture = crate::storage::db::test_support::Fixture::canonical().await;
    let database = &fixture.database;
    migrate(database).await.unwrap();
    sqlx::raw_sql(
        "drop index agent_runs_terminal_notice;
         alter table agent_runs rename column terminal_message_id to usage_limit_message_id;
         create unique index agent_runs_usage_limit_notice on agent_runs(usage_limit_message_id)
             where usage_limit_message_id is not null;
         delete from canonical_schema_migrations where version=71020100;",
    )
    .execute(database.pool())
    .await
    .unwrap();

    crate::storage::db::test_support::seed_chat(database, 1).await;
    queries::runs::fixture::insert_agent_run(database, "old", 1, "{}")
        .await
        .unwrap();
    sqlx::raw_sql(
        "insert into messages(id,chat_id,role,content) values(1,1,'error','Usage limit');
         update agent_runs set usage_limit_message_id=1 where id='old';",
    )
    .execute(database.pool())
    .await
    .unwrap();

    super::runs::migrate_agent_runs(database).await.unwrap();
    super::runs::migrate_agent_runs(database).await.unwrap();
    let (message, content): (i64, String) = sqlx::query_as(
        "select r.terminal_message_id,m.content from agent_runs r
             join messages m on m.id=r.terminal_message_id where r.id='old'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!((message, content.as_str()), (1, "Usage limit"));
    assert!(!sqlx::query_scalar::<_, bool>(
        "select exists(select 1 from pragma_table_info('agent_runs') where name='usage_limit_message_id')",
    )
    .fetch_one(database.pool())
    .await
    .unwrap());
    let indexes: Vec<(String, bool, bool)> = sqlx::query_as(
        "select name,\"unique\",partial from pragma_index_list('agent_runs')
             where name in ('agent_runs_usage_limit_notice','agent_runs_terminal_notice')",
    )
    .fetch_all(database.pool())
    .await
    .unwrap();
    assert_eq!(
        indexes,
        vec![("agent_runs_terminal_notice".into(), true, true)]
    );
    sqlx::query("delete from messages where id=1")
        .execute(database.pool())
        .await
        .unwrap();
    let link: Option<i64> =
        sqlx::query_scalar("select terminal_message_id from agent_runs where id='old'")
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert_eq!(link, None);
}

#[tokio::test]
async fn usage_limit_resume_upgrade_defaults_to_off_and_survives_reopen() {
    let fixture = crate::storage::db::test_support::Fixture::canonical().await;
    let database = &fixture.database;
    migrate(database).await.unwrap();
    sqlx::raw_sql(
        "drop index agent_runs_resume_at_reset;
        drop index agent_runs_terminal_notice;
        alter table agent_runs drop column terminal_message_id;
        alter table agent_runs drop column resumed_trigger;
        alter table agent_runs drop column resume_at_reset;
        alter table agent_runs drop column resumed_at;
        alter table agent_runs drop column resumed_account_label;
        delete from canonical_schema_migrations where version in (71017082,71017083,71020100);",
    )
    .execute(database.pool())
    .await
    .unwrap();
    crate::storage::db::test_support::seed_chat(database, 1).await;
    queries::runs::fixture::insert_agent_run(database, "old", 1, "{}")
        .await
        .unwrap();
    migrate(database).await.unwrap();
    let on: bool = sqlx::query_scalar("select resume_at_reset from agent_runs where id='old'")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert!(!on);
    let mut tx = database.write_transaction().await.unwrap();
    queries::runs::resume::set_flag_in(&mut tx, "old", true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    sqlx::query("update agent_runs set resumed_at=123,resumed_account_label='Kept' where id='old'")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("alter table agent_runs drop column resumed_trigger")
        .execute(database.pool())
        .await
        .unwrap();
    let file = fixture.root.join("fixture.sqlite3");
    let reopened = Database::connect(&format!("sqlite://{}", file.display()))
        .await
        .unwrap();
    migrate(&reopened).await.unwrap();
    let legacy: (i64, String, String) = sqlx::query_as(
        "select resumed_at,resumed_account_label,resumed_trigger from agent_runs where id='old'",
    )
    .fetch_one(reopened.pool())
    .await
    .unwrap();
    assert_eq!(legacy, (123, "Kept".into(), "unknown".into()));
    assert!(
        sqlx::query_scalar::<_, bool>("select resume_at_reset from agent_runs where id='old'")
            .fetch_one(reopened.pool())
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn sqlite_credential_values_upgrade_preserves_existing_provider_rows() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("drop table credential_values")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("delete from settings_semantic_migrations where name='sqlite_credential_values'")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into provider_credentials(account_id,protected_blob,updated_at) values('retained','bootstrap://provider.retained',1)").execute(database.pool()).await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("insert into credential_values(key,value) values('named.test','saved-value')")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    let provider: String = sqlx::query_scalar(
        "select protected_blob from provider_credentials where account_id='retained'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(
        provider, "bootstrap://provider.retained",
        "there is no automatic import"
    );
    let value: String =
        sqlx::query_scalar("select value from credential_values where key='named.test'")
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert_eq!(value, "saved-value");
    let recorded: bool = sqlx::query_scalar("select exists(select 1 from settings_semantic_migrations where name='sqlite_credential_values')").fetch_one(database.pool()).await.unwrap();
    assert!(recorded);
}

#[tokio::test]
async fn task_upgrade_removes_redundant_lock_and_allows_new_execution() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query(
        "create table task_admission_lock(id integer primary key, generation bigint not null)",
    )
    .execute(database.pool())
    .await
    .unwrap();
    sqlx::query("insert into task_admission_lock values(1,0)")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    assert!(!sqlx::query_scalar::<_, bool>(
        "select exists(select 1 from sqlite_schema where name='task_admission_lock')"
    )
    .fetch_one(database.pool())
    .await
    .unwrap());
    crate::storage::db::test_support::seed_user(&database, "owner").await;
    crate::storage::db::test_support::seed_chat(&database, 1).await;
    crate::storage::db::test_support::seed_task(&database, 1, "Task").await;
    queries::runs::submissions::fixture::insert_agent_run(&database, "task-run", 1, "{}")
        .await
        .unwrap();
    crate::storage::db::test_support::attach_task_execution(
        &database,
        1,
        "operation",
        "task-run",
        1,
    )
    .await;
    assert_eq!(
        sqlx::query_scalar::<_, String>("select run_id from task_executions where task_id=1")
            .fetch_one(database.pool())
            .await
            .unwrap(),
        "task-run"
    );
}

#[tokio::test]
async fn upgrade_adds_chat_worktree_and_maps_old_workspace_write_choices() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    // An installed database from before the chat worktree column and new access levels.
    sqlx::query("alter table chat_runtime_selections drop column access_scope")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("alter table chat_runtime_selections add column access_scope text check(access_scope in ('read_only','project_only','full_access'))").execute(database.pool()).await.unwrap();
    sqlx::query("delete from canonical_schema_migrations where version=710053")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("alter table chat_runtime_selections drop column worktree_path")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("delete from canonical_schema_migrations where version=710052")
        .execute(database.pool())
        .await
        .unwrap();
    crate::storage::db::test_support::seed_chat(&database, 1).await;
    sqlx::query("insert into chat_runtime_selections(chat_id,agent_id,provider_id,model_id,thinking_variant,access_scope) values(1,'a','p','m','High','project_only')").execute(database.pool()).await.unwrap();
    migrate(&database).await.unwrap();
    migrate(&database).await.unwrap();
    let kept = queries::conversations::load_chat_runtime(&database, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.worktree, None);
    assert_eq!(kept.model_id, "m");
    assert_eq!(
        kept.access_scope,
        Some(kanto_contracts::runs::access::AccessScope::WorkspaceWrite)
    );
    let mut tx = database.write_transaction().await.unwrap();
    queries::runs::chat_admission::save_worktree(&mut tx, 1, Some(".kanto/worktrees/fix"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        queries::conversations::load_chat_runtime(&database, 1)
            .await
            .unwrap()
            .unwrap()
            .worktree
            .as_deref(),
        Some(".kanto/worktrees/fix")
    );
}

#[tokio::test]
async fn legacy_runtime_default_seeds_configuration_only_once() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("delete from machine_configuration")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into default_runtime_selection(id,agent_id,provider_id,model_id,thinking_variant,updated_at) values(1,'coding','openai','gpt','low','1')")
        .execute(database.pool()).await.unwrap();
    crate::configuration::service::migrate(&database)
        .await
        .unwrap();
    let config = queries::configuration::load_configuration(&database)
        .await
        .unwrap();
    let selection = config.default_runtime.as_ref().unwrap();
    assert_eq!(
        (
            &*selection.agent_id,
            &*selection.provider_id,
            &*selection.model_id
        ),
        ("coding", "openai", "gpt")
    );
    sqlx::query("update default_runtime_selection set model_id='obsolete'")
        .execute(database.pool())
        .await
        .unwrap();
    crate::configuration::service::migrate(&database)
        .await
        .unwrap();
    assert_eq!(
        queries::configuration::load_configuration(&database)
            .await
            .unwrap(),
        config
    );
}

#[tokio::test]
async fn memory_upgrade_removes_turn_insertion_revocation() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    crate::storage::db::test_support::seed_user(&database, "owner").await;
    crate::storage::db::test_support::seed_chat(&database, 1).await;
    sqlx::query("create trigger memory_original_run_insert after insert on agent_runs begin update memory_original_scope_epochs set epoch=epoch+1 where chat_id=NEW.chat_id; end")
        .execute(database.pool()).await.unwrap();
    migrate(&database).await.unwrap();
    let before: i64 =
        sqlx::query_scalar("select epoch from memory_original_scope_epochs where chat_id=1")
            .fetch_one(database.pool())
            .await
            .unwrap();
    queries::runs::submissions::fixture::insert_agent_run(&database, "next-turn", 1, "{}")
        .await
        .unwrap();
    let after: i64 =
        sqlx::query_scalar("select epoch from memory_original_scope_epochs where chat_id=1")
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert_eq!(before, after);
    sqlx::query("delete from agent_runs where id='next-turn'")
        .execute(database.pool())
        .await
        .unwrap();
    let removed: i64 =
        sqlx::query_scalar("select epoch from memory_original_scope_epochs where chat_id=1")
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert!(
        removed > after,
        "run removal must still invalidate captured authority"
    );
}

#[tokio::test]
async fn upgrades_allow_running_job_reports_and_preserve_existing_reports() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    crate::storage::db::test_support::seed_user(&database, "owner").await;
    crate::storage::db::test_support::seed_chat(&database, 1).await;
    queries::runs::submissions::fixture::insert_agent_run(&database, "report-run", 1, "{}")
        .await
        .unwrap();
    sqlx::query("drop table root_reports")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("create table root_reports(id integer primary key,child_run_id text unique references agent_runs(id) on delete cascade,job_id text references background_jobs(id) on delete cascade,chat_id integer not null references chats(id) on delete cascade,ready_at integer,outcome text check(outcome in ('completed','failed','cancelled','interrupted')),content text,consumed_message_id integer,blocked text,check((child_run_id is null) <> (job_id is null)),check((ready_at is null and outcome is null and content is null) or (ready_at is not null and outcome is not null and content is not null)))")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into root_reports(id,child_run_id,chat_id,ready_at,outcome,content) values(17,'report-run',1,1,'completed','saved report')")
        .execute(database.pool()).await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("update root_reports set outcome='running' where id=17")
        .execute(database.pool())
        .await
        .unwrap();
    let content: String = sqlx::query_scalar("select content from root_reports where id=17")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(content, "saved report");
    migrate(&database).await.unwrap();
}

#[tokio::test]
async fn upgrades_reset_claim_trigger_for_existing_installations() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("drop trigger settings97_reset_claim_authority")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("create trigger settings97_reset_claim_authority after insert on provider_reset_operations begin update provider_reset_operations set authority_json='old-trigger' where operation_id=new.operation_id; end").execute(database.pool()).await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("insert into provider_reset_operations(operation_id,principal_id,provider_id,account_id,subject_key,quota_revision,benefit_id,state,updated_at) values('upgrade-check','owner','fixture','missing','subject',1,'benefit','claimed',1)").execute(database.pool()).await.unwrap();
    let authority: String = sqlx::query_scalar(
        "select authority_json from provider_reset_operations where operation_id='upgrade-check'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(authority, "[]");
}

#[tokio::test]
async fn removes_shadow_bot_revisions_on_installed_databases() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query(
        "create table maintenance_bot_revisions(bot_id text primary key,revision integer not null)",
    )
    .execute(database.pool())
    .await
    .unwrap();
    for statement in [
        "create trigger maintenance_bot_insert_revision after insert on bots begin insert or replace into maintenance_bot_revisions values('old',1); end",
        "create trigger maintenance_bot_update_revision after update on bots begin insert or replace into maintenance_bot_revisions values('old',1); end",
        "create trigger maintenance_bot_delete_revision after delete on bots begin insert or replace into maintenance_bot_revisions values('old',1); end",
    ] {
        sqlx::query(statement)
            .execute(database.pool())
            .await
            .unwrap();
    }
    migrate(&database).await.unwrap();
    let shadows: i64 = sqlx::query_scalar(
        "select count(*) from sqlite_master where name like 'maintenance_bot_%'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(shadows, 0);
    sqlx::query("insert into users values('owner','owner','admin',1,1,1)")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into bots(id,principal_id,name,icon,instructions,agent_id,created_at) values('bot','owner','Kept','agent','','coding',1)").execute(database.pool()).await.unwrap();
    sqlx::query("update bots set name='Updated',revision=revision+1 where id='bot'")
        .execute(database.pool())
        .await
        .unwrap();
    assert_eq!(
        crate::storage::db::queries::bots::by_id(&database, "owner", "bot")
            .await
            .unwrap()
            .unwrap()
            .name,
        "Updated"
    );
}

#[tokio::test]
async fn upgrades_preserve_owner_profile_roles_and_selections() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("insert into users values('owner','owner','admin',1,1,1)")
        .execute(database.pool())
        .await
        .unwrap();
    for id in ["coding", "review", "workflow"] {
        sqlx::query("insert into agents(id,name,is_main_agent,is_subagent,description,icon,provider,model,default_thinking_variant,prompt) values($1,$1,0,1,'Custom','agent','fixture','model','default','Owner instructions') on conflict(id) do update set is_main_agent=0,is_subagent=1,prompt='Owner instructions'")
            .bind(id).execute(database.pool()).await.unwrap();
    }
    sqlx::query("update agents set name='Coding agent',description='Owner description',is_subagent=0 where id='coding'").execute(database.pool()).await.unwrap();
    sqlx::query("insert into chats(id,title) values(1,'Kept')")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into chat_runtime_selections(chat_id,agent_id,provider_id,model_id,thinking_variant) values(1,'review','fixture','model','default')").execute(database.pool()).await.unwrap();
    sqlx::query("insert or replace into default_runtime_selection(id,agent_id,provider_id,model_id,thinking_variant) values(1,'workflow','fixture','model','default')").execute(database.pool()).await.unwrap();
    sqlx::query("delete from machine_configuration")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("delete from canonical_schema_migrations where version=8")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    migrate(&database).await.unwrap();
    let profiles = queries::registry::list_agents(&database).await.unwrap();
    assert!(profiles
        .iter()
        .all(|a| !a.is_main_agent && a.prompt == "Owner instructions"));
    let coding = profiles.iter().find(|a| a.id == "coding").unwrap();
    assert!(!coding.is_subagent);
    assert_eq!(coding.description, "Owner description");
    assert_eq!(
        queries::conversations::load_chat_runtime(&database, 1)
            .await
            .unwrap()
            .unwrap()
            .agent_id,
        "review"
    );
    let config = crate::configuration::service::current(&database)
        .await
        .unwrap();
    assert_eq!(config.default_runtime.unwrap().agent_id, "workflow");
    assert!(config.agents.iter().all(|a| !a.is_main_agent));
    let coding = config.agents.iter().find(|a| a.id == "coding").unwrap();
    assert!(!coding.is_subagent);
    assert_eq!(coding.description, "Owner description");
}

async fn upgrade_historical_database(followups: bool) {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(include_str!("fixtures/before_followups.sql"))
        .execute(database.pool())
        .await
        .unwrap();
    if followups {
        sqlx::raw_sql(include_str!("fixtures/after_followups.sql"))
            .execute(database.pool())
            .await
            .unwrap();
    }
    migrate(&database).await.unwrap();
    migrate(&database).await.unwrap();

    let retained: (String, String, String, String, bool, String, String) = sqlx::query_as(
        "select c.title,m.content,p.title,a.label,a.enabled,s.value_key,k.protected_blob from chats c join messages m on m.chat_id=c.id join projects p on p.id=c.project_id join provider_accounts a on a.id='account' join named_secrets s on s.id='secret' join provider_credentials k on k.account_id=a.id where c.id=11 and m.id=13",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(
        retained,
        (
            "Saved chat".into(),
            "日本語 👩‍💻 retained message".into(),
            "Saved project".into(),
            "Saved account".into(),
            false,
            "protected-value-key".into(),
            "opaque encrypted credential".into(),
        )
    );
    let preferences = queries::configuration::load_app_preferences(&database)
        .await
        .unwrap();
    assert_eq!(preferences.display_name, "Saved name");
    assert_eq!(preferences.custom_instructions, "Keep these instructions");
    let run = queries::runs::agent_run_execution(&database, "old-run")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run.0, "completed");
    assert_eq!(run.3, "old-run");
    let memory = queries::memory::load_memory(&database, "memory", Some(1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(memory.content, "Exact memory bytes");
    let reset: (String, Option<String>, Option<i64>) = sqlx::query_as(
        "select state,authority_json,effect_at from provider_reset_operations where operation_id='reset'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(
        reset,
        (
            if followups {
                "dispatching"
            } else {
                "checking_outcome"
            }
            .into(),
            None,
            None
        )
    );
    if !followups {
        queries::providers::reset_operations::recover_interrupted(&database, 100)
            .await
            .unwrap();
        let state: String = sqlx::query_scalar(
            "select state from provider_reset_operations where operation_id='reset'",
        )
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert_eq!(state, "checking_outcome");
        let competing = sqlx::query("insert into provider_reset_operations(operation_id,principal_id,provider_id,account_id,subject_key,quota_revision,benefit_id,state,updated_at,authority_json) select 'competing',principal_id,provider_id,account_id,subject_key,quota_revision,'other','claimed',100,'[]' from provider_reset_operations where operation_id='reset' on conflict do nothing").execute(database.pool()).await.unwrap();
        assert_eq!(competing.rows_affected(), 0);
    }
    let media: (String, Option<String>, Option<i64>) = sqlx::query_as(
        "select json_extract(view_json,'$.project_id'),remote_operation,cancel_requested_at from media_operations where operation_id='media'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(media, ("folder".into(), None, None));
    let fingerprint: bool = sqlx::query_scalar("select exists(select 1 from pragma_table_info('media_operations') where name='fingerprint')")
        .fetch_one(database.pool()).await.unwrap();
    assert!(!fingerprint);
    sqlx::query("insert into media_operations(operation_id,principal_id,project_id,revision,view_json,state,updated_at) select 'media-new',principal_id,project_id,1,view_json,'accepted',1 from media_operations where operation_id='media'")
        .execute(database.pool()).await.unwrap();

    // Old databases may retain unused columns, but must expose every current one.
    let fresh = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&fresh).await.unwrap();
    let columns: Vec<(String, String)> = sqlx::query_as(
        "select s.name,p.name from sqlite_schema s join pragma_table_info(s.name) p where s.type='table' and s.name not like 'sqlite_%' order by s.name,p.cid",
    )
    .fetch_all(fresh.pool())
    .await
    .unwrap();
    for (table, column) in columns {
        let exists: bool =
            sqlx::query_scalar("select exists(select 1 from pragma_table_info($1) where name=$2)")
                .bind(&table)
                .bind(&column)
                .fetch_one(database.pool())
                .await
                .unwrap();
        assert!(exists, "missing {table}.{column}");
    }
    let violations = sqlx::query("pragma foreign_key_check")
        .fetch_all(database.pool())
        .await
        .unwrap();
    assert!(violations.is_empty());
}

#[tokio::test]
async fn upgrades_before_followups_preserve_user_data() {
    upgrade_historical_database(false).await;
}

#[tokio::test]
async fn upgrades_after_followups_preserve_user_data() {
    upgrade_historical_database(true).await;
}

// The schema as of 2026-10-21, before columns and triggers were removed from
// it. Columns or triggers the code dropped must not survive an upgrade where
// they would refuse its writes.
#[tokio::test]
async fn upgrades_drop_retired_required_columns_and_triggers() {
    let fresh = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&fresh).await.unwrap();
    let database = Database::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(include_str!("fixtures/before_simplify.sql"))
        .execute(database.pool())
        .await
        .unwrap();
    // The fixture holds only the schema; a real database of that age had
    // recorded every migration version.
    let versions: Vec<(i64, String, i64)> =
        sqlx::query_as("select version,name,applied_at from canonical_schema_migrations")
            .fetch_all(fresh.pool())
            .await
            .unwrap();
    for (version, name, applied_at) in versions {
        if name == "question_dismissal" {
            continue;
        }
        sqlx::query(
            "insert into canonical_schema_migrations(version,name,applied_at) values($1,$2,$3)",
        )
        .bind(version)
        .bind(name)
        .bind(applied_at)
        .execute(database.pool())
        .await
        .unwrap();
    }
    migrate(&database).await.unwrap();
    migrate(&database).await.unwrap();
    let fresh_columns: Vec<(String, String)> = sqlx::query_as(
        "select s.name,p.name from sqlite_schema s join pragma_table_info(s.name) p where s.type='table'",
    )
    .fetch_all(fresh.pool())
    .await
    .unwrap();
    let required: Vec<(String, String)> = sqlx::query_as(
        "select s.name,p.name from sqlite_schema s join pragma_table_info(s.name) p where s.type='table' and p.\"notnull\" and p.dflt_value is null and p.pk=0",
    )
    .fetch_all(database.pool())
    .await
    .unwrap();
    let fresh_tables: Vec<String> = fresh_columns.iter().map(|(t, _)| t.clone()).collect();
    for (table, column) in required {
        assert!(
            !fresh_tables.contains(&table)
                || fresh_columns.contains(&(table.clone(), column.clone())),
            "old databases keep required {table}.{column}"
        );
    }
    let triggers = |database: Database| async move {
        sqlx::query_scalar::<_, String>("select name from sqlite_schema where type='trigger'")
            .fetch_all(database.pool())
            .await
            .unwrap()
    };
    let fresh_triggers = triggers(fresh).await;
    for trigger in triggers(database).await {
        assert!(
            fresh_triggers.contains(&trigger),
            "old databases keep trigger {trigger}"
        );
    }
}

#[tokio::test]
async fn fresh_schema_omits_unused_engine_sessions_and_embedding_leases() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    let obsolete: bool = sqlx::query_scalar(
        "select exists(select 1 from sqlite_schema where name='chat_engine_sessions') or exists(select 1 from pragma_table_info('embedding_jobs') where name='lease_expires_at')",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert!(!obsolete);
}

#[tokio::test]
async fn removes_manual_task_result_acknowledgement_from_installed_databases() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    sqlx::query("alter table task_results add column acknowledged_at bigint")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    let old: i64 = sqlx::query_scalar(
        "select count(*) from pragma_table_info('task_results') where name='acknowledged_at'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(old, 0);
    use crate::storage::db::test_support;
    test_support::seed_user(&database, "owner").await;
    test_support::seed_task(&database, 71, "result").await;
    test_support::seed_chat(&database, 1).await;
    queries::runs::submissions::fixture::insert_agent_run(&database, "result-run", 1, "{}")
        .await
        .unwrap();
    test_support::attach_task_execution(&database, 71, "result-operation", "result-run", 1).await;
    let mut tx = database.pool().begin().await.unwrap();
    sqlx::query("update agent_runs set lifecycle_status='completed' where id='result-run'")
        .execute(&mut *tx)
        .await
        .unwrap();
    queries::tasks::settle(&mut tx, "result-run", 1)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let result = queries::tasks::find_result(&database, 71, "owner")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.handle.run_id, "result-run");
}

#[tokio::test]
async fn upgrades_stop_invalidating_embedding_scope_for_ordinary_chat_turns() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    crate::storage::db::test_support::seed_user(&db, "owner").await;
    crate::storage::db::test_support::seed_chat(&db, 1).await;
    for sql in [
        "drop trigger if exists memory_original_run_insert",
        "create trigger memory_original_run_insert after insert on agent_runs begin update memory_original_scope_epochs set epoch=epoch+1 where chat_id=new.chat_id; end",
        "drop trigger memory_original_run_delete",
        "create trigger memory_original_run_delete after delete on agent_runs begin update memory_original_scope_epochs set epoch=epoch+1 where chat_id=old.chat_id; end",
    ] {
        sqlx::query(sql).execute(db.pool()).await.unwrap();
    }
    migrate(&db).await.unwrap();
    let epoch = |db: Database| async move {
        sqlx::query_scalar::<_, i64>(
            "select epoch from memory_original_scope_epochs where chat_id=1",
        )
        .fetch_one(db.pool())
        .await
        .unwrap()
    };
    let before = epoch(db.clone()).await;
    queries::runs::submissions::fixture::insert_agent_run(&db, "ordinary-turn", 1, "{}")
        .await
        .unwrap();
    assert_eq!(epoch(db.clone()).await, before);
    sqlx::query("insert into projects(id,title) values(99,'New project')")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("update chats set project_id=99 where id=1")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(
        epoch(db.clone()).await > before,
        "real source binding changes still invalidate work"
    );
}

#[tokio::test]
async fn legacy_readable_blocks_survive_cursor_removal_and_materialize_once() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    crate::storage::db::test_support::seed_chat(&db, 1).await;
    queries::runs::submissions::fixture::insert_agent_run(&db, "legacy", 1, "{}")
        .await
        .unwrap();
    sqlx::query(
        "create table engine_observation_cursors(run_id text,stream_id text,sequence integer)",
    )
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query("insert into engine_observation_cursors values('legacy','stream',3)")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("insert into engine_readable_blocks(run_id,block_id,role,content,closed) values('legacy','block','assistant','Received legacy text',0)").execute(db.pool()).await.unwrap();
    migrate(&db).await.unwrap();
    let exists: bool = sqlx::query_scalar(
        "select exists(select 1 from sqlite_master where name='engine_observation_cursors')",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert!(!exists);
    for _ in 0..2 {
        queries::runs::engine_observation::materialize_pending(&db, "legacy")
            .await
            .unwrap();
    }
    let texts: Vec<String> =
        sqlx::query_scalar("select content from messages where chat_id=1 and role='assistant'")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(texts, ["Received legacy text"]);
    let events = queries::runs::agent_events_after(&db, "legacy", 0)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
}

#[tokio::test]
async fn provider_method_upgrade_preserves_accounts_and_stores_changes() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    sqlx::query("create table provider_accounts(id text primary key,provider_id text not null,label text not null,enabled boolean not null default true,created_at bigint not null,updated_at bigint not null)").execute(database.pool()).await.unwrap();
    sqlx::query("insert into provider_accounts(id,provider_id,label,enabled,created_at,updated_at) values('account','custom','Kept',1,0,0)").execute(database.pool()).await.unwrap();
    queries::providers::create_provider_tables(&database)
        .await
        .unwrap();
    let mut account = queries::providers::account_by_id(&database, "account")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.label, "Kept");
    assert_eq!(account.method, "api_key");
    account.method = "changed".into();
    queries::providers::upsert_account(&database, &account, None, 1)
        .await
        .unwrap();
    assert_eq!(
        queries::providers::account_by_id(&database, "account")
            .await
            .unwrap()
            .unwrap()
            .method,
        "changed"
    );
    queries::providers::create_provider_tables(&database)
        .await
        .unwrap();
    assert_eq!(
        queries::providers::account_by_id(&database, "account")
            .await
            .unwrap()
            .unwrap()
            .method,
        "changed"
    );
}

#[tokio::test]
async fn provider_region_upgrade_adds_an_empty_region_and_keeps_accounts() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    sqlx::query("create table provider_accounts(id text primary key,provider_id text not null,label text not null,enabled boolean not null default true,created_at bigint not null,updated_at bigint not null)").execute(database.pool()).await.unwrap();
    sqlx::query("insert into provider_accounts(id,provider_id,label,enabled,created_at,updated_at) values('account','alibaba','Kept',1,0,0)").execute(database.pool()).await.unwrap();
    queries::providers::create_provider_tables(&database)
        .await
        .unwrap();
    let mut account = queries::providers::account_by_id(&database, "account")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.label, "Kept");
    assert_eq!(account.region, "");
    account.region = "cn".into();
    queries::providers::upsert_account(&database, &account, None, 1)
        .await
        .unwrap();
    queries::providers::create_provider_tables(&database)
        .await
        .unwrap();
    assert_eq!(
        queries::providers::account_by_id(&database, "account")
            .await
            .unwrap()
            .unwrap()
            .region,
        "cn"
    );
}

#[tokio::test]
async fn provider_attempt_method_upgrade_adds_an_empty_method_and_keeps_attempts() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    sqlx::query("create table provider_connection_attempts(id text primary key,provider_id text not null,account_id text,auth_kind text not null,status text not null,verification_uri text,user_code text,expires_at bigint,error text,updated_at bigint not null)").execute(database.pool()).await.unwrap();
    sqlx::query("insert into provider_connection_attempts(id,provider_id,auth_kind,status,updated_at) values('attempt','openai','oauth','pending',0)").execute(database.pool()).await.unwrap();
    queries::providers::create_provider_tables(&database)
        .await
        .unwrap();
    let method: String =
        sqlx::query_scalar("select method from provider_connection_attempts where id='attempt'")
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert_eq!(method, "");
    sqlx::query("update provider_connection_attempts set method='codex_signin' where id='attempt'")
        .execute(database.pool())
        .await
        .unwrap();
    queries::providers::create_provider_tables(&database)
        .await
        .unwrap();
    let kept: String =
        sqlx::query_scalar("select method from provider_connection_attempts where id='attempt'")
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert_eq!(kept, "codex_signin");
}

#[tokio::test]
async fn provider_oauth_revision_upgrade_keeps_existing_attempt_owners() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    sqlx::query("create table provider_oauth_scopes(attempt_id text primary key, principal_id text not null)")
        .execute(database.pool()).await.unwrap();
    sqlx::query("insert into provider_oauth_scopes values('sign-in','owner')")
        .execute(database.pool())
        .await
        .unwrap();
    queries::providers::create_provider_tables(&database)
        .await
        .unwrap();
    let scope: (String, Option<i64>) = sqlx::query_as(
        "select principal_id,expected_revision from provider_oauth_scopes where attempt_id='sign-in'",
    )
    .fetch_one(database.pool()).await.unwrap();
    assert_eq!(scope, ("owner".into(), None));
}

#[tokio::test]
async fn bot_approval_values_upgrade_to_saved_asks() {
    use kanto_contracts::bots::BotScope;
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    for sql in [
        "alter table bots rename column ask_first to approval_policy",
        r#"insert into bots(id,principal_id,name,icon,agent_id,approval_policy,projects_json,created_at) values
            ('chosen','owner','Chosen','agent','coding','ask','{"some":[{"project_id":"lab","mode":"live"},{"project_id":"notes","mode":"copy"}]}',1),
            ('all','owner','All','agent','coding','ask','{"all":{"copy":false}}',1),
            ('auto','owner','Auto','agent','coding','auto','{"all":{"copy":false}}',1)"#,
    ] {
        sqlx::query(sql).execute(database.pool()).await.unwrap();
    }
    migrate(&database).await.unwrap();
    migrate(&database).await.unwrap();
    for (id, asks) in [
        (
            "chosen",
            vec![
                BotScope::Commands,
                BotScope::Project("lab".into()),
                BotScope::Project("notes".into()),
            ],
        ),
        ("all", vec![BotScope::Commands, BotScope::AllProjects]),
        ("auto", vec![]),
    ] {
        assert_eq!(
            queries::bots::by_id(&database, "owner", id)
                .await
                .unwrap()
                .unwrap()
                .ask_first,
            asks
        );
    }
    assert!(sqlx::query("select approval_policy from bots")
        .execute(database.pool())
        .await
        .is_err());
}

#[tokio::test]
async fn bot_machine_column_upgrades_to_the_engine_setting_and_keeps_bots() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    // An installed database from before engines: a machine column, and the
    // connector authority trigger that names it. The trigger must go first.
    for sql in [
        "drop trigger connector_epoch_bot_update",
        "alter table bots drop column engine",
        "alter table bots add column machine text not null default ''",
        "insert into bots(id,principal_id,name,icon,instructions,agent_id,provider,model,thinking_variant,machine,created_at,revision) values('retained','owner','Retained','agent','keep these','coding','','','','paired',1,3)",
        "create trigger connector_epoch_bot_update after update of id,machine on bots begin insert into connector_authority_epochs(kind,id,epoch) values('bot',old.id,1) on conflict(kind,id) do update set epoch=epoch+1; end",
    ] {
        sqlx::query(sql).execute(database.pool()).await.unwrap();
    }
    migrate(&database).await.unwrap();
    let engine: String = sqlx::query_scalar("select engine from bots where id='retained'")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(engine, r#"{"kind":"host"}"#);
    let machine_left: bool = sqlx::query_scalar(
        "select exists(select 1 from pragma_table_info('bots') where name='machine')",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert!(!machine_left);
    let instructions: String =
        sqlx::query_scalar("select instructions from bots where id='retained'")
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert_eq!(instructions, "keep these");
    // The recreated trigger names the engine: changing it advances the bot's authority epoch.
    let epoch: i64 = sqlx::query_scalar(
        "select epoch from connector_authority_epochs where kind='bot' and id='retained'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    sqlx::query(
        "update bots set engine='{\"kind\":\"sandbox\",\"network\":false}' where id='retained'",
    )
    .execute(database.pool())
    .await
    .unwrap();
    let advanced: i64 = sqlx::query_scalar(
        "select epoch from connector_authority_epochs where kind='bot' and id='retained'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert!(advanced > epoch);
    migrate(&database).await.unwrap();
}

#[tokio::test]
async fn secret_name_lists_upgrade_keeps_bots_and_projects_with_empty_lists() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    // An installed database from before the saved secret name lists.
    sqlx::query("alter table bots drop column secrets")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("alter table projects drop column secrets")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("delete from canonical_schema_migrations where version=71114101")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into bots(id,principal_id,name,icon,agent_id,created_at) values('retained-bot','owner','Bot','B','agent',1)")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into projects(id,title) values(98,'Kept project')")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    migrate(&database).await.unwrap();
    let bot = queries::bots::by_id(&database, "owner", "retained-bot")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bot.name, "Bot");
    assert!(bot.secrets.is_empty());
    let project: String = sqlx::query_scalar("select secrets from projects where id=98")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(project, "[]");
}

#[tokio::test]
async fn bot_model_selection_survives_upgrade_and_save_readback() {
    use kanto_contracts::{
        bots::{NewBot, UpdateBot},
        providers::pools::ModelSelection,
    };
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    for sql in [
        "drop trigger connector_epoch_bot_update",
        "alter table bots drop column model_selection",
        "delete from canonical_schema_migrations where version=71015102",
        "insert into bots(id,principal_id,name,icon,agent_id,created_at) values('bot','owner','Bot','agent','agent',1)",
    ] {
        sqlx::query(sql).execute(database.pool()).await.unwrap();
    }
    migrate(&database).await.unwrap();
    let read = || queries::bots::by_id(&database, "owner", "bot");
    assert_eq!(read().await.unwrap().unwrap().model_selection, None);
    let pool = ModelSelection::PoolAlias {
        pool_id: "pool".into(),
        alias_id: "alias".into(),
        revision: 4,
    };
    for (revision, selection) in [(1, Some(pool)), (2, None)] {
        let request = UpdateBot {
            id: "bot".into(),
            expected_revision: revision,
            draft: NewBot {
                name: "Bot".into(),
                agent_id: "agent".into(),
                model_selection: selection.clone(),
                ..Default::default()
            },
        };
        let saved = queries::bots::update(&database, "owner", &request)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.model_selection, selection);
        assert_eq!(read().await.unwrap().unwrap(), saved);
    }
}

#[tokio::test]
async fn project_grant_columns_upgrade_keeps_saved_bots_and_projects() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    // SQLite refuses to drop a column a trigger names, so the trigger goes first.
    sqlx::query("drop trigger connector_epoch_bot_update")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("alter table bots drop column projects_json")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("alter table workspaces drop column bot_copy_method")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("drop table bot_project_copies")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into bots(id,principal_id,name,icon,agent_id,created_at) values('bot_saved','owner','Saved','agent','agent',1)")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into workspaces(id,principal_id,label,path,device,inode) values('ws_saved','owner','Saved','/tmp/saved','1','2')")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    let bot = queries::bots::by_id(&database, "owner", "bot_saved")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bot.name, "Saved");
    assert_eq!(
        bot.projects,
        kanto_contracts::bots::BotProjects::default(),
        "a bot saved before grants reaches no project"
    );
    assert_eq!(
        queries::projects::bot_copy_method(&database, "ws_saved")
            .await
            .unwrap(),
        None,
        "a project saved before the override inherits the machine default"
    );
    let mut tx = database.write_transaction().await.unwrap();
    queries::projects::set_bot_copy_method(&mut tx, "owner", "ws_saved", None, Some("plain_copy"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    migrate(&database).await.unwrap();
    assert_eq!(
        queries::projects::bot_copy_method(&database, "ws_saved")
            .await
            .unwrap()
            .as_deref(),
        Some("plain_copy")
    );
    let copies_table: bool = sqlx::query_scalar(
        "select exists(select 1 from sqlite_schema where type='table' and name='bot_project_copies')",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert!(copies_table, "the copy record table is restored on upgrade");
}

#[tokio::test]
async fn bot_grant_changes_bump_the_bot_authority_on_upgrade() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    // An install from before grants kept the trigger that ignored the grant column.
    sqlx::query("drop trigger connector_epoch_bot_update")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("create trigger connector_epoch_bot_update after update of id,principal_id,agent_id,instructions,provider,model,thinking_variant,engine,ask_first on bots when old.id is not new.id or old.principal_id is not new.principal_id or old.agent_id is not new.agent_id or old.instructions is not new.instructions or old.provider is not new.provider or old.model is not new.model or old.thinking_variant is not new.thinking_variant or old.engine is not new.engine or old.ask_first is not new.ask_first begin\n  insert into connector_authority_epochs(kind,id,epoch) values('bot',old.id,1) on conflict(kind,id) do update set epoch=epoch+1;\nend")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into bots(id,principal_id,name,icon,agent_id,created_at) values('bot_epoch','owner','Epoch','agent','agent',1)")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    let before: i64 = sqlx::query_scalar(
        "select epoch from connector_authority_epochs where kind='bot' and id='bot_epoch'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    sqlx::query("update bots set projects_json='{\"all\":{\"copy\":true}}' where id='bot_epoch'")
        .execute(database.pool())
        .await
        .unwrap();
    let after: i64 = sqlx::query_scalar(
        "select epoch from connector_authority_epochs where kind='bot' and id='bot_epoch'",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert!(
        after > before,
        "a grant change must invalidate runs bound to the old bot authority"
    );
}

#[tokio::test]
async fn bot_face_seed_upgrade_keeps_saved_bots_with_an_empty_seed() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    // An installed database from before generated faces.
    sqlx::query("alter table bots drop column avatar_seed")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into bots(id,principal_id,name,icon,agent_id,created_at,revision) values('retained-bot','owner','Bot','B','agent',1,4)")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    migrate(&database).await.unwrap();
    let bot = queries::bots::by_id(&database, "owner", "retained-bot")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bot.name, "Bot");
    assert_eq!(bot.revision, 4);
    assert_eq!(
        bot.avatar_seed, "",
        "a bot saved before faces draws from its id"
    );
    let update = kanto_contracts::bots::UpdateBot {
        id: "retained-bot".into(),
        expected_revision: 4,
        draft: kanto_contracts::bots::NewBot {
            name: "Bot".into(),
            icon: "B".into(),
            avatar_seed: "juno".into(),
            agent_id: "agent".into(),
            ..Default::default()
        },
    };
    let saved = queries::bots::update(&database, "owner", &update)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.avatar_seed, "juno");
}

#[tokio::test]
async fn attention_seen_upgrade_adds_the_table_and_keeps_what_was_there() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    // An install from before the attention feed has neither the table nor its record.
    sqlx::query("drop table attention_seen")
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("delete from canonical_schema_migrations where version=$1")
        .bind(super::attention::VERSION)
        .execute(database.pool())
        .await
        .unwrap();
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('kept','kept','admin',true,0,0) on conflict(id) do nothing")
        .execute(database.pool())
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    let user: bool = sqlx::query_scalar("select exists(select 1 from users where id='kept')")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert!(user, "the upgrade leaves existing rows alone");
    // The new table starts empty, takes a seen mark once, and survives another upgrade.
    queries::attention::mark_seen(&database, "kept", "run-failed:run", 5)
        .await
        .unwrap();
    queries::attention::mark_seen(&database, "kept", "run-failed:run", 9)
        .await
        .unwrap();
    migrate(&database).await.unwrap();
    let seen: Vec<i64> =
        sqlx::query_scalar("select seen_at from attention_seen where principal_id='kept'")
            .fetch_all(database.pool())
            .await
            .unwrap();
    assert_eq!(seen, [5], "the first mark is the one that stays");
    assert!(
        super::bookkeeping::applied(&database, super::attention::VERSION)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn chat_bot_lists_upgrade_keeps_a_single_bot_chat_with_that_bot_as_lead() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&database).await.unwrap();
    // An installed database from before group chats: one bot per chat, kept in a column.
    for sql in [
        "drop trigger if exists memory_original_chat_bots_insert",
        "drop trigger if exists memory_original_chat_bots_delete",
        "drop trigger if exists memory_original_bot_update",
        "drop table chat_bot_turns",
        "drop table chat_bots",
        "alter table chats add column bot_id text references bots(id) on delete set null",
        "insert into bots(id,principal_id,name,icon,agent_id,created_at) values('old-bot','owner','Old bot','B','agent',1)",
        "insert into chats(id,title,bot_id) values(7,'Bot chat','old-bot'),(8,'Plain chat',null)",
    ] {
        sqlx::query(sql).execute(database.pool()).await.unwrap();
    }
    migrate(&database).await.unwrap();
    migrate(&database).await.unwrap();
    let ids = queries::bots::bot_ids_for(&database, &[7, 8])
        .await
        .unwrap();
    assert_eq!(ids.get(&7), Some(&vec!["old-bot".to_owned()]));
    assert_eq!(ids.get(&8), None, "a plain chat stays plain");
    let lead = queries::bots::for_chat(&database, 7)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lead.id, "old-bot");
    let column_left: bool = sqlx::query_scalar(
        "select exists(select 1 from pragma_table_info('chats') where name='bot_id')",
    )
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert!(!column_left, "the single-bot column is dropped");
    // Another bot can join, and the first stays the lead.
    sqlx::query("insert into bots(id,principal_id,name,icon,agent_id,created_at) values('new-bot','owner','New bot','N','agent',2)")
        .execute(database.pool())
        .await
        .unwrap();
    let both = queries::bots::add_to_chat(&database, "owner", 7, "new-bot")
        .await
        .unwrap();
    assert_eq!(both, ["old-bot", "new-bot"]);
}

#[tokio::test]
async fn tool_policy_settings_upgrade_preserves_old_rule_meanings() {
    use kanto_contracts::tools::policy::{RuleChoice, ToolPolicy};
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    sqlx::query("delete from canonical_schema_migrations where name='tool_rule_choices'")
        .execute(db.pool())
        .await
        .unwrap();
    for (old, expected) in [
        ("inherit", RuleChoice::Allow),
        ("deny", RuleChoice::Block),
        ("always_ask", RuleChoice::Block),
    ] {
        crate::storage::db::test_support::seed_user(&db, old).await;
        let policy = serde_json::json!({"rules": [{
            "tool": "file_read", "approval": old, "enabled": true, "granted": false, "paths": ["src"]
        }]});
        sqlx::query("insert into tool_policy_settings values($1,7,$2)")
            .bind(old)
            .bind(policy.to_string())
            .execute(db.pool())
            .await
            .unwrap();
        let mut tx = db.transaction().await.unwrap();
        let view = queries::tool_policy_settings::load(&mut tx, old)
            .await
            .unwrap();
        assert_eq!(view.revision, 7);
        assert_eq!(view.policy.rules[0].rule, expected);
        assert!(!view.policy.rules[0].granted);
        assert_eq!(
            view.policy.rules[0].paths.as_deref(),
            Some(&["src".to_string()][..])
        );
        tx.commit().await.unwrap();
    }
    migrate(&db).await.unwrap();
    let rows: Vec<(i64, String)> =
        sqlx::query_as("select revision,policy from tool_policy_settings order by principal_id")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(rows.len(), 3);
    for ((revision, policy), expected) in
        rows.into_iter()
            .zip([RuleChoice::Block, RuleChoice::Block, RuleChoice::Allow])
    {
        assert_eq!(revision, 7);
        assert_eq!(
            serde_json::from_str::<ToolPolicy>(&policy).unwrap().rules[0].rule,
            expected
        );
    }
}

#[tokio::test]
async fn bot_ask_notification_upgrade_preserves_feed_positions_and_questions() {
    use kanto_contracts::device_preferences::NotificationKind;
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    sqlx::raw_sql(
        r#"delete from canonical_schema_migrations where name='bot_ask_notification_kind';
           insert into users(id,username,role,enabled,created_at,updated_at) values('owner','Owner','admin',true,1,1);
           insert into device_committed_notifications(cursor,principal_id,event_id,kind_json)
           values(5,'owner','bot-ask:old','"approval"'),(6,'owner','question:old','"question"');"#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    migrate(&db).await.unwrap();
    migrate(&db).await.unwrap();
    let mut tx = db.transaction().await.unwrap();
    let page =
        queries::device_notifications::page(&mut tx, "owner", "fixture-runtime", Some(4), 32)
            .await
            .unwrap();
    let events: Vec<_> = page
        .events
        .iter()
        .map(|e| (e.cursor, e.event_id.as_str(), e.kind))
        .collect();
    assert_eq!(
        events,
        [
            (5, "bot-ask:old", NotificationKind::BotAsk),
            (6, "question:old", NotificationKind::Question)
        ]
    );
}

#[tokio::test]
async fn bot_asks_upgrade_preserves_existing_runs() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    sqlx::raw_sql(
        "drop table bot_asks; delete from canonical_schema_migrations where name='bot_asks'",
    )
    .execute(db.pool())
    .await
    .unwrap();
    crate::storage::db::test_support::seed_chat(&db, 1).await;
    queries::runs::submissions::fixture::insert_agent_run(&db, "old-run", 1, "{}")
        .await
        .unwrap();
    migrate(&db).await.unwrap();
    migrate(&db).await.unwrap();
    sqlx::query("insert into bot_asks(id,run_id,bot_id,chat_id,scope,action,created_at,answer) values('ask','old-run','bot',1,'commands','run a command',0,'stopped')")
        .execute(db.pool()).await.unwrap();
}

#[tokio::test]
async fn chat_steering_upgrade_preserves_prior_messages_and_marks_applied_steering() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    sqlx::raw_sql("delete from canonical_schema_migrations where name='chat_steering';
        alter table messages drop column steered;
        alter table task_steering drop column attachments_json;
        alter table worker_steering drop column attachments_json;
        insert into users(id,username,role,created_at,updated_at) values('owner','owner','admin',1,1);
        insert into chats(id,title) values(1,'Chat');
        insert into agent_runs(id,chat_id,request_json,status) values('old',1,'{}','completed');
        insert into messages(id,chat_id,role,content) values(1,1,'user','Original'),(2,1,'user','Sent later');
        insert into worker_steering(run_id,sequence,operation_id,message,principal_id,received_at,applied_message_id)
            values('old',1,'send','Sent later','owner',1,2);")
        .execute(db.sqlite_pool().unwrap()).await.unwrap();
    migrate(&db).await.unwrap();
    let rows = queries::conversations::load_chat(&db, 1).await.unwrap();
    assert_eq!(
        (rows[0].content.as_str(), rows[0].steered),
        ("Original", false)
    );
    assert_eq!(
        (rows[1].content.as_str(), rows[1].steered),
        ("Sent later", true)
    );
}

#[tokio::test]
async fn questions_upgrade_preserves_answers_and_allows_dismissal() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    sqlx::raw_sql(r#"delete from canonical_schema_migrations where name='question_dismissal';
        drop table pending_questions;
        create table pending_questions(id text primary key,chat_id integer not null references chats(id) on delete cascade,run_id text not null references agent_runs(id) on delete cascade,tool_call_id text not null,questions_json text not null,created_at integer not null,answer_json text,answered_at integer,status text not null check(status in ('pending','answered','cancelled')),unique(run_id,tool_call_id));
        create unique index pending_questions_run on pending_questions(run_id) where status='pending';
        insert into chats(id,title) values(999,'Question');
        insert into agent_runs(id,chat_id,request_json,status) values('old-question',999,'{}','completed');
        insert into pending_questions(id,chat_id,run_id,tool_call_id,questions_json,created_at,answer_json,answered_at,status)
            values('old-answer',999,'old-question','answered-call','[]',1,'[["Yes"]]',2,'answered'),
                  ('old-pending',999,'old-question','pending-call','[]',3,null,null,'pending');"#)
        .execute(db.pool()).await.unwrap();

    migrate(&db).await.unwrap();
    let answer: (String, String, i64) = sqlx::query_as(
        "select status,answer_json,answered_at from pending_questions where id='old-answer'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(answer, ("answered".into(), r#"[["Yes"]]"#.into(), 2));
    sqlx::query("update pending_questions set status='dismissed' where id='old-pending'")
        .execute(db.pool())
        .await
        .unwrap();
    migrate(&db).await.unwrap();
    let dismissed: String =
        sqlx::query_scalar("select status from pending_questions where id='old-pending'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(dismissed, "dismissed");
}

#[tokio::test]
async fn historical_retry_events_remain_readable_after_upgrade() {
    use kanto_contracts::{providers::ProviderFailureReason, runs::AgentEvent};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    sqlx::raw_sql(r#"delete from canonical_schema_migrations where name='typed_provider_retry_events';
        insert into chats(id,title) values(1,'Chat');
        insert into agent_runs(id,chat_id,request_json,status) values('old',1,'{}','completed');
        insert into agent_run_events(run_id,sequence,event_json) values('old',1,
            '{"type":"retry_scheduled","turn":1,"attempt":2,"delay_ms":250,"reason":"historical failure"}');"#)
        .execute(db.pool()).await.unwrap();
    migrate(&db).await.unwrap();
    assert_eq!(
        crate::runs::events::events_after(&db, "old", 0)
            .await
            .unwrap(),
        [(
            1,
            AgentEvent::RetryScheduled {
                turn: 1,
                attempt: 2,
                max: 2,
                delay_ms: 250,
                reason: ProviderFailureReason::Other,
                user_started: false,
            }
        )],
    );
}

#[tokio::test]
async fn retry_receipt_upgrade_leaves_unlinked_history_alone() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    sqlx::raw_sql(
        "delete from canonical_schema_migrations where name='canonical_turn_retry_receipts';
        drop table run_retry_receipts;
        alter table agent_runs drop column user_turn_message_id;
        insert into chats(id,title) values(1,'Old chat');
        insert into messages(id,chat_id,role,content) values(1,1,'user','original bytes');
        insert into agent_runs(id,chat_id,request_json,status) values('old',1,'{ }','failed');",
    )
    .execute(db.pool())
    .await
    .unwrap();
    migrate(&db).await.unwrap();
    migrate(&db).await.unwrap();
    let row: (String, String, Option<i64>) = sqlx::query_as("select r.request_json,m.content,r.user_turn_message_id from agent_runs r join messages m on m.chat_id=r.chat_id where r.id='old'")
        .fetch_one(db.pool()).await.unwrap();
    assert_eq!(row, ("{ }".into(), "original bytes".into(), None));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("select count(*) from run_retry_receipts")
            .fetch_one(db.pool())
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn import_plan_upgrade_expires_pending_and_preserves_settled_and_cleanup() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    migrate(&db).await.unwrap();
    crate::storage::db::test_support::seed_user(&db, "owner").await;
    sqlx::raw_sql(r#"delete from canonical_schema_migrations where name='bound_import_plan';
        insert into maintenance_previews values
        ('pending','owner','import',1,12345,'{"old":"preview"}','preview',null),
        ('settled','owner','import',2,12345,'','applied',
            '{"preview_id":"settled","outcome":"applied","new_chat_ids":[17],"imported_agent_ids":[],"verified":true}'),
        ('clean','owner','cleanup',1,12345,'{"keep":"me"}','preview',null);"#)
        .execute(db.pool()).await.unwrap();
    migrate(&db).await.unwrap();
    migrate(&db).await.unwrap();
    let pending: (i64, String) =
        sqlx::query_as("select expires_at,payload from maintenance_previews where id='pending'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(pending, (0, String::new()));
    let clean: (i64, String) =
        sqlx::query_as("select expires_at,payload from maintenance_previews where id='clean'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(clean, (12345, r#"{"keep":"me"}"#.into()));
    let settled: String =
        sqlx::query_scalar("select result from maintenance_previews where id='settled'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    let result: kanto_contracts::data_maintenance::ImportResult =
        serde_json::from_str(&settled).unwrap();
    assert_eq!(result.new_chat_ids, [17]);
    assert_eq!(result.expected_revision, 1);
    assert!(result.decisions.is_empty());
}
