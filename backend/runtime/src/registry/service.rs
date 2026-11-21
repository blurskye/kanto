//! Sidebar registry policy: table validation and title cleaning.
use crate::storage::db::Database;
use kanto_contracts::conversations::sessions::StoredProject;

/// List one sidebar table's records. Project rows are owned by the projects
/// store; the other tables are registry records.
pub async fn list_sidebar_items(
    database: &Database,
    table: &str,
) -> anyhow::Result<Vec<StoredProject>> {
    if table == "projects" {
        return crate::storage::db::queries::projects::list_sidebar_projects(database).await;
    }
    crate::storage::db::queries::registry::list_sidebar(database, table).await
}

/// Create a sidebar record for a validated table with a cleaned title.
pub async fn create_sidebar_item(
    database: &Database,
    table: &str,
    title: &str,
    location: Option<&str>,
) -> anyhow::Result<i64> {
    let fallback = match table {
        "projects" => "Untitled project",
        "tasks" => "Untitled task",
        "workflows" => "Untitled workflow",
        _ => anyhow::bail!("invalid sidebar table"),
    };
    let title = crate::projects::service::clean_title(title, fallback);
    let location = location.map(str::trim).filter(|value| !value.is_empty());
    if table == "projects" {
        return crate::storage::db::queries::projects::create_project(database, &title, location)
            .await;
    }
    crate::storage::db::queries::registry::create_sidebar_item(database, table, &title, location)
        .await
}
