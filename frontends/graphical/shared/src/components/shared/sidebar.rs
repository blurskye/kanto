use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;

use crate::components::shared::icons::MatchIcon;
use crate::features::conversations::state::SidebarChat;

mod account;
mod organize;
mod reorder;
mod style;
pub(crate) use account::{provide as provide_account, AccountHost, AccountMenu, MachineRow};
pub(crate) use style::ShellParityStyle;
pub(crate) mod browse;
pub(crate) mod tabs;
#[cfg(test)]
mod tests;
use organize::ChatRow;
pub(crate) use organize::{DropArea, OrganizationStatus, StatusGlyph, WideRows};
pub(crate) use reorder::{DragScroll, ReorderList};
