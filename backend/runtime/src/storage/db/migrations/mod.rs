//! Domain schemas and upgrades for existing SQLite databases.
//! Domains invoke their named migration; historical version records are retained.

mod access_levels;
pub(crate) mod attention;
pub(crate) mod bookkeeping;
mod bot_asks;
pub(crate) mod bots;
pub mod canonical;
pub(crate) mod chat_seen;
pub mod chat_settings;
pub mod composer_drafts;
pub(crate) mod configuration_operations;
pub mod connectors;
pub mod data_maintenance;
pub(crate) mod device_notifications;
pub mod git_operations;
pub mod hooks;
pub(crate) mod installation_updates;
pub(crate) mod installed_tool_settings;
pub mod model_settings;
pub mod named_secrets;
pub(crate) mod projects;
pub(crate) mod provider_http_identity;
pub(crate) mod provider_operations;
pub mod provider_pools;
pub mod provider_usage;
pub mod runs;
pub mod schedules;
pub(crate) mod secret_lists;
pub mod tasks;
mod tool_names;
pub(crate) mod workflows;

pub use bookkeeping::{applied, record, record_in};

pub(crate) mod conversation_calls;

pub(crate) mod browser;
pub(crate) mod media;
pub(crate) mod memory;

#[cfg(test)]
mod upgrade_tests;
