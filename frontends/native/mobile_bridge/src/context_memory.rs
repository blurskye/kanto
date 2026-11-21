//! Memory settings, shared instructions, the memory file and chat-scoped records.

use crate::api::{InstructionsView, MemorySettingsView, SavedMemoriesPage, SavedMemoryRow};
use crate::machines::{self, describe};
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::context_memory::original::{reference, MemoryOperationsConnection};
use kanto_contracts::memory::{
    operations::{
        DeleteMemory, MemoryOperationIntent, MemoryOperationOutcome, SaveMemorySettings,
        SubmitMemoryOperation,
    },
    MemoryKind, MemoryMode, UpdateMemoryRequest,
};
use kanto_frontend_shared::memory::{mode_help, mode_label};

pub(crate) async fn settings(machine_id: String) -> Result<MemorySettingsView, String> {
    let connection = machines::connection(&machine_id)?;
    let snapshot = connection
        .context_memory_settings()
        .await
        .map_err(describe)?;
    let mode = snapshot.settings.mode;
    Ok(MemorySettingsView {
        revision: snapshot.revision,
        mode: mode.as_str().into(),
        mode_label: mode_label(mode).to_owned(),
        mode_help: mode_help(mode).to_owned(),
        budget_tokens: snapshot.settings.context_budget_tokens,
    })
}

pub(crate) async fn save_settings(
    machine_id: String,
    request: MemorySettingsView,
) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    let mut value = connection
        .context_memory_settings()
        .await
        .map_err(describe)?;
    if value.revision != request.revision {
        return Err(
            "These settings changed. Reopen memory settings to review the saved version.".into(),
        );
    }
    value.settings.mode = match request.mode.as_str() {
        "off" => MemoryMode::Off,
        "file" => MemoryMode::File,
        "direct" => MemoryMode::Direct,
        "agent" => MemoryMode::Agent,
        _ => return Err("Choose a memory mode.".into()),
    };
    if !(256..=8192).contains(&request.budget_tokens) {
        return Err("Memory size must be between 256 and 8192 tokens.".into());
    }
    value.settings.context_budget_tokens = request.budget_tokens;
    let operation_id = format!(
        "phone-memory-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(describe)?
            .as_nanos()
    );
    let intent = MemoryOperationIntent::Settings(SaveMemorySettings {
        operation_id,
        value,
    });
    let reference = reference(
        machines::runtime_id(&machine_id, &connection).await?,
        &intent,
    )
    .map_err(describe)?;
    let status = connection
        .submit_memory_operation(SubmitMemoryOperation { reference, intent })
        .await
        .map_err(describe)?;
    match status.outcome {
        MemoryOperationOutcome::ConfirmedSettings(_) => Ok(()),
        MemoryOperationOutcome::Refused(_) => Err(
            "Memory settings were not saved. Reopen settings to review the saved version.".into(),
        ),
        _ => Err("The save was not confirmed. Reopen settings to check the saved version.".into()),
    }
}

pub(crate) async fn instructions(machine_id: String) -> Result<InstructionsView, String> {
    let connection = machines::connection(&machine_id)?;
    let configuration = connection.load_configuration().await.map_err(describe)?;
    Ok(InstructionsView {
        revision: configuration.revision,
        text: configuration.preferences.custom_instructions,
    })
}

pub(crate) async fn save_instructions(
    machine_id: String,
    revision: i64,
    text: String,
) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    let mut configuration = connection.load_configuration().await.map_err(describe)?;
    if configuration.revision != revision {
        return Err(
            "These settings changed. Close and reopen the editor to review the saved version."
                .into(),
        );
    }
    configuration.preferences.custom_instructions = text;
    connection
        .save_configuration(configuration)
        .await
        .map_err(describe)?;
    Ok(())
}

pub(crate) async fn save_file(
    machine_id: String,
    expected: String,
    text: String,
) -> Result<(), String> {
    machines::connection(&machine_id)?
        .save_context_memory_file(expected, text)
        .await
        .map_err(describe)
}

pub(crate) async fn records(
    machine_id: String,
    chat_id: i64,
    query: String,
    after: Option<String>,
) -> Result<SavedMemoriesPage, String> {
    let page = machines::connection(&machine_id)?
        .inspect_context_memories(chat_id, query, after)
        .await
        .map_err(describe)?;
    Ok(SavedMemoriesPage {
        more: page.more,
        records: page
            .records
            .into_iter()
            .map(|record| SavedMemoryRow {
                id: record.id,
                version: record.version,
                when: record.when,
                pinned: record.pinned,
                title: record.title,
                folder: record.folder,
                kind: record.kind.label().into(),
                scope: match record.scope {
                    kanto_contracts::memory::MemoryScope::Session => "This chat",
                    kanto_contracts::memory::MemoryScope::Project => "This project",
                    kanto_contracts::memory::MemoryScope::User => "All chats",
                }
                .into(),
                content: record.content,
                sources: record
                    .sources
                    .into_iter()
                    .map(|source| {
                        if source.note.is_empty() {
                            format!("{} · Chat {}", source.source_type, source.chat_id)
                        } else {
                            format!(
                                "{} · Chat {} · {}",
                                source.source_type, source.chat_id, source.note
                            )
                        }
                    })
                    .collect(),
                updated_at: record.updated_at,
            })
            .collect(),
    })
}

pub(crate) async fn save_record(
    machine_id: String,
    chat_id: i64,
    record: SavedMemoryRow,
    title: String,
    content: String,
    delete: bool,
) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    let mutation_id = format!(
        "phone-memory-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(describe)?
            .as_nanos()
    );
    let intent = if delete {
        MemoryOperationIntent::Delete(DeleteMemory {
            chat_id,
            id: record.id,
            expected_version: record.version,
            mutation_id,
            confirmed: true,
        })
    } else {
        if title.trim().is_empty() || content.trim().is_empty() {
            return Err("Enter a title and content.".into());
        }
        let kind = match record.kind.as_str() {
            "Fact" => MemoryKind::Fact,
            "Preference" => MemoryKind::Preference,
            "Lesson" => MemoryKind::Lesson,
            "Decision" => MemoryKind::Decision,
            _ => return Err("This memory kind is not supported.".into()),
        };
        MemoryOperationIntent::Correct(UpdateMemoryRequest {
            chat_id,
            id: record.id,
            expected_version: record.version,
            title,
            content,
            folder: record.folder,
            kind,
            when: record.when,
            pinned: record.pinned,
            mutation_id,
            provenance: Some("your edit".into()),
        })
    };
    let reference = reference(
        machines::runtime_id(&machine_id, &connection).await?,
        &intent,
    )
    .map_err(describe)?;
    let status = connection
        .submit_memory_operation(SubmitMemoryOperation { reference, intent })
        .await
        .map_err(describe)?;
    match status.outcome {
        MemoryOperationOutcome::ConfirmedMemory(_) => Ok(()),
        MemoryOperationOutcome::Refused(_) => Err(
            "This memory could not be changed. Your edit was kept. Close and reopen it to review the saved version.".into(),
        ),
        _ => Err("The change was not confirmed. Your edit was kept. Close and reopen it to check the saved version.".into()),
    }
}

pub(crate) async fn memory_file(machine_id: String) -> Result<String, String> {
    let connection = machines::connection(&machine_id)?;
    connection
        .load_context_memory_file()
        .await
        .map_err(describe)
}
