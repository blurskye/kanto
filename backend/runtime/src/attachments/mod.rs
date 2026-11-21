//! Owns attachment access checks, uploads, previews and the files attached to a run.
//! `service::upload`, `service::read`, `service::claim` and `Uploads` in `uploads`
//! are the main entry points.
//! HTTP routes and response mapping belong to the API; database queries belong to
//! `storage::db::queries::attachments`.

pub mod blob_store;
pub mod codec;
mod preview;
pub mod service;
pub mod uploads;

#[cfg(test)]
mod tests;

/// Typed failure markers the API ingress maps onto HTTP status codes. They live
/// here so repository errors and their transport mapping stay one type.
#[derive(Debug)]
pub enum Failure {
    Forbidden,
    Invalid,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Forbidden => "Attachment access is not authorized.",
            Self::Invalid => "The attachment metadata or content is invalid.",
        })
    }
}

impl std::error::Error for Failure {}
