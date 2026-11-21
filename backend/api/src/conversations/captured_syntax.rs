//! Authenticated read-only stored evidence; composition supplies the parser owner.
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::Extension;
use kanto_contracts::conversations::captured_syntax::*;
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;
#[cfg(all(feature = "server", unix))]
use kanto_runtime::projects::language::LanguageService;
#[cfg(all(feature = "server", unix))]
use std::sync::Arc;

#[post("/api/conversations/captured-syntax", principal: Extension<Principal>, owner: Extension<Arc<LanguageService>>)]
pub async fn captured_tool_syntax(
    request: CapturedSyntaxRequest,
) -> Result<CapturedSyntaxView, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        if !request.valid() {
            return Err(ServerFnError::new("Invalid highlighting request."));
        }
        return owner
            .captured_syntax(&principal, request)
            .await
            .map_err(|_| ServerFnError::new("Highlighting isn't available; the file changed."));
    }
    #[cfg(not(all(feature = "server", unix)))]
    {
        let _ = request;
        Err(ServerFnError::new(
            "Highlighting isn't available on this machine.",
        ))
    }
}
