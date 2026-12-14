use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
};
use serde_json::Value;

use crate::{errors::ApiError, models::ChatCompletionRequest, providers::openai::OpenAiProvider};

/// Validate and forward a chat-completions request to the configured OpenAI model.
#[utoipa::path(
    post,
    path = "/v1/chat/completions",
    request_body = ChatCompletionRequest,
    responses(
        (status = 200, description = "OpenAI chat completion", body = Value),
        (status = 400, description = "Invalid request", body = crate::errors::ErrorEnvelope),
        (status = 413, description = "Request body exceeds 1 MiB"),
        (status = 502, description = "Upstream provider error"),
        (status = 503, description = "Provider is not configured or is rate limited"),
        (status = 504, description = "Upstream provider timeout")
    )
)]
pub async fn chat_completions(
    State(provider): State<OpenAiProvider>,
    payload: Result<Json<ChatCompletionRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(request) = payload.map_err(ApiError::from_json_rejection)?;
    request.validate()?;

    Ok(Json(provider.chat_completion(&request).await?))
}
