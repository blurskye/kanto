//! Hook settings use the same authenticated client operations as web Settings.
use crate::machines::{self, describe};
use kanto_client::hooks::HooksConnection;
use kanto_contracts::hooks::*;

fn encode(value: &impl serde::Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

pub(crate) async fn list(machine_id: String) -> Result<String, String> {
    let connection = machines::connection(&machine_id)?;
    encode(&connection.hooks().await.map_err(describe)?)
}

pub(crate) async fn identity(machine_id: String) -> Result<String, String> {
    machines::connection(&machine_id)?
        .hook_identity()
        .await
        .map_err(describe)
}

macro_rules! mutation {
    ($name:ident, $request:ty, $method:ident) => {
        pub(crate) async fn $name(machine_id: String, request: String) -> Result<String, String> {
            let request: $request = serde_json::from_str(&request).map_err(|e| e.to_string())?;
            let connection = machines::connection(&machine_id)?;
            encode(&connection.$method(request).await.map_err(describe)?)
        }
    };
}
mutation!(save, HookSaveRequest, save_hook);
mutation!(enable, HookEnableRequest, enable_hook);
mutation!(delete, HookDeleteRequest, delete_hook);
mutation!(duplicate, HookDuplicateRequest, duplicate_hook);
mutation!(import, HookImportRequest, import_hooks);
mutation!(activity, HookActivityRequest, hook_activity);
mutation!(test, HookTestRequest, test_hook);

pub(crate) async fn preview(
    machine_id: String,
    id: String,
    revision: i64,
) -> Result<String, String> {
    let connection = machines::connection(&machine_id)?;
    encode(
        &connection
            .preview_hook_test(id, revision)
            .await
            .map_err(describe)?,
    )
}
