//! Thin typed ingress; composition supplies one runtime owner and verified caller.
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::Extension;
use kanto_contracts::projects::language::*;
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;
#[cfg(all(feature = "server", unix))]
use kanto_runtime::projects::language::{LanguageRefusal, LanguageService, LiveLanguageCaller};
#[cfg(all(feature = "server", unix))]
use std::sync::Arc;

#[post("/api/projects/language/open", principal: Extension<Principal>, owner: Extension<Arc<LanguageService>>)]
pub async fn open_language_document(
    request: OpenDocument,
) -> Result<DocumentOpened, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        return owner.open(&principal, request).await.map_err(error);
    }
    #[cfg(not(all(feature = "server", unix)))]
    {
        let _ = request;
        Err(ServerFnError::new(
            "Project language services require a supported backend.",
        ))
    }
}
#[post("/api/projects/language/change", principal: Extension<Principal>, owner: Extension<Arc<LanguageService>>)]
pub async fn change_language_document(
    request: ChangeDocument,
) -> Result<DocumentVersion, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        return owner.change(&principal, request).await.map_err(error);
    }
    #[cfg(not(all(feature = "server", unix)))]
    {
        let _ = request;
        Err(ServerFnError::new(
            "Project language services require a supported backend.",
        ))
    }
}
#[post("/api/projects/language/syntax", principal: Extension<Principal>, owner: Extension<Arc<LanguageService>>)]
pub async fn project_syntax(request: SyntaxRequest) -> Result<SyntaxView, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        return owner.syntax(&principal, request).await.map_err(error);
    }
    #[cfg(not(all(feature = "server", unix)))]
    {
        let _ = request;
        Err(ServerFnError::new(
            "Project language services require a supported backend.",
        ))
    }
}
#[post("/api/projects/language/lsp", caller: Extension<LiveLanguageCaller>, owner: Extension<Arc<LanguageService>>)]
pub async fn project_language_operation(
    request: LanguageRequest,
) -> Result<LanguageReply, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        return owner.lsp(&caller, request).await.map_err(error);
    }
    #[cfg(not(all(feature = "server", unix)))]
    {
        let _ = request;
        Err(ServerFnError::new(
            "Project language services require a supported backend.",
        ))
    }
}
#[post("/api/projects/language/validate-edits", principal: Extension<Principal>, owner: Extension<Arc<LanguageService>>)]
pub async fn validate_language_edits(
    request: ValidateEdits,
) -> Result<Vec<BufferEditProposal>, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        return owner
            .validate_edits(&principal, request)
            .await
            .map_err(error);
    }
    #[cfg(not(all(feature = "server", unix)))]
    {
        let _ = request;
        Err(ServerFnError::new(
            "Project language services require a supported backend.",
        ))
    }
}
#[post("/api/projects/language/close", principal: Extension<Principal>, owner: Extension<Arc<LanguageService>>)]
pub async fn close_language_document(request: DocumentVersion) -> Result<(), ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        return owner.close(&principal, request).await.map_err(error);
    }
    #[cfg(not(all(feature = "server", unix)))]
    {
        let _ = request;
        Err(ServerFnError::new(
            "Project language services require a supported backend.",
        ))
    }
}
#[post("/api/projects/language/cancel", principal: Extension<Principal>, owner: Extension<Arc<LanguageService>>)]
pub async fn cancel_language_request(request: CancelLanguageRequest) -> Result<(), ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        return owner.cancel(&principal, request).await.map_err(error);
    }
    #[cfg(not(all(feature = "server", unix)))]
    {
        let _ = request;
        Err(ServerFnError::new(
            "Project language services require a supported backend.",
        ))
    }
}
#[cfg(all(feature = "server", unix))]
fn error(error: anyhow::Error) -> ServerFnError {
    // Domain errors here contain no server stderr/protocol bodies/credentials.
    if let Some(refusal) = error.downcast_ref::<LanguageRefusal>() {
        return ServerFnError::ServerError {
            code: refusal.status,
            message: refusal.message.into(),
            details: None,
        };
    }
    ServerFnError::new(error.to_string())
}

#[cfg(all(test, feature = "server", unix))]
mod tests {
    use super::*;

    #[test]
    fn a_refused_language_request_is_a_client_error_with_its_message() {
        let refused = error(
            LanguageRefusal {
                status: 400,
                message: "Invalid language chat context.",
            }
            .into(),
        );
        assert!(matches!(
            refused,
            ServerFnError::ServerError { code: 400, ref message, .. }
                if message == "Invalid language chat context."
        ));
    }
}
