//! Owns listing and creation of sidebar records, including title validation.
//! `service::list_sidebar_items` and `service::create_sidebar_item` are the entry points.
//! These records do not start agent work; `tasks` owns executable tasks and
//! `runs` owns agent execution.

pub mod service;
