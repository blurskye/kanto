use dioxus::server::axum::{
    extract::{Extension, Json, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use kanto_contracts::conversations::steering::{ChatSteerConflict, SteerChat};
use kanto_runtime::{attachments::Failure, identity::caller::AuthenticatedCaller};

pub(crate) async fn steer_chat(
    Extension(caller): Extension<AuthenticatedCaller>,
    Path(chat): Path<i64>,
    Json(input): Json<SteerChat>,
) -> Response {
    match kanto_runtime::tasks::steering::submit_chat(&caller, chat, &input).await {
        Ok(true) => Json(()).into_response(),
        Ok(false) => (StatusCode::CONFLICT, Json(ChatSteerConflict::NoActiveRun)).into_response(),
        Err(error) if matches!(error.downcast_ref::<Failure>(), Some(Failure::Forbidden)) => {
            StatusCode::FORBIDDEN.into_response()
        }
        Err(_) => StatusCode::UNPROCESSABLE_ENTITY.into_response(),
    }
}
