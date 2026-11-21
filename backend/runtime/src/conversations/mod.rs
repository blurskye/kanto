//! Owns chat history, goals, drafts, forks, message editing and inspection views.
//! `service::create_chat`, `service::load_chat`, `goals::save_chat_goal` and
//! `forks::fork_chat` are the main entry points; `normalize_goal` validates goal text.
//! It does not run the agent loop; `runs` owns execution and
//! `storage::db::queries::conversations` owns conversation database queries.

/// The chat vanished or another writer changed the expected goal revision.
#[derive(Debug)]
pub struct GoalConflict;
impl std::fmt::Display for GoalConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Chat is missing or its goal changed; reload before updating.")
    }
}
impl std::error::Error for GoalConflict {}

pub fn normalize_goal(value: Option<&str>) -> anyhow::Result<Option<&str>> {
    value
        .map(|value| {
            let value = value.trim();
            anyhow::ensure!(
                !value.is_empty() && value.len() <= 8192 && !value.contains('\0'),
                "A goal must contain 1–8192 bytes of text. Use /goal --clear to remove it."
            );
            Ok(value)
        })
        .transpose()
}

pub mod captured_syntax;
pub mod drafts;
pub mod edit;
pub mod forks;
pub mod goals;
pub mod inspection;
pub mod order;
pub mod service;
pub mod transcript;

#[cfg(test)]
mod tests;

pub mod calls;
