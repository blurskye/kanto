//! Migrate each domain after the tables it depends on. Existing version records
//! remain in place; each owner creates its current schema and upgrades older tables.

use crate::storage::db::{queries, Database};

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    crate::identity::IdentityService::new(database.clone())
        .migrate()
        .await?;
    crate::machines::MachineService::new(
        database.clone(),
        crate::identity::IdentityService::new(database.clone()),
    )
    .migrate()
    .await?;
    crate::providers::data::AdapterData::migrate(database).await?;
    queries::providers::create_provider_tables(database).await?;
    // Repair the reset trigger's referenced tables before run migrations rename tables.
    super::provider_usage::migrate(database).await?;
    queries::conversations::migrate_chat_core(database).await?;
    super::chat_seen::migrate(database).await?;
    queries::conversations::migrate_chat_goals(database).await?;
    crate::conversations::order::migrate(database).await?;
    crate::projects::Projects::new(database.clone())
        .migrate()
        .await?;
    queries::projects::migrate(database).await?;
    super::projects::migrate(database).await?;
    queries::configuration::migrate_app_preferences(database).await?;
    queries::registry::migrate_app_metadata(database).await?;
    queries::registry::migrate_agent_tools(database).await?;
    super::runs::migrate_agent_runs(database).await?;
    queries::attachments::migrate_attachments(database).await?;
    queries::attachments::migrate_attachment_scopes(database).await?;
    queries::todos::migrate_chat_todos(database).await?;
    queries::registry::migrate_legacy_app_columns(database).await?;
    queries::configuration::migrate_composer_stick_to_bottom(database).await?;
    queries::configuration::migrate_subagent_preferences(database).await?;
    queries::conversations::migrate_provider_message_payloads(database).await?;
    crate::configuration::service::migrate_skill_preferences(database).await?;
    queries::conversations::migrate_tool_presentations(database).await?;
    crate::bots::migrate_bots(database).await?;
    queries::conversations::migrate_message_attachments(database).await?;
    super::tasks::migrate(database).await?;
    super::tasks::migrate_chat_steering(database).await?;
    queries::memory::migrate_memory(database).await?;
    crate::configuration::service::migrate(database).await?;
    super::model_settings::migrate(database).await?;
    super::chat_settings::migrate(database).await?;
    super::git_operations::migrate(database).await?;
    super::composer_drafts::migrate(database).await?;
    super::named_secrets::migrate(database).await?;
    super::provider_pools::migrate(database).await?;
    super::connectors::migrate(database).await?;
    super::hooks::migrate(database).await?;
    super::schedules::migrate(database).await?;
    super::access_levels::migrate(database).await?;
    super::data_maintenance::migrate(database).await?;
    super::data_maintenance::migrate_import_plan(database).await?;
    super::media::migrate(database).await?;
    super::installed_tool_settings::migrate(database).await?;
    super::provider_http_identity::migrate(database).await?;
    super::device_notifications::migrate(database).await?;
    super::device_notifications::upgrade_bot_ask_kind(database).await?;
    super::installation_updates::migrate(database).await?;
    super::provider_operations::migrate(database).await?;
    super::configuration_operations::migrate(database).await?;
    super::workflows::migrate(database).await?;
    super::browser::migrate(database).await?;
    super::conversation_calls::migrate(database).await?;
    super::tool_names::migrate(database).await?;
    super::installed_tool_settings::upgrade_rule_choices(database).await?;
    super::secret_lists::migrate(database).await?;
    super::attention::migrate(database).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn canonical_order_is_idempotent_on_a_fresh_database() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        migrate(&database).await.unwrap();
        migrate(&database).await.unwrap();
    }
}
