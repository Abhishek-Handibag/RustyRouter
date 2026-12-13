use axum::{Json, extract::rejection::JsonRejection};

use crate::{
    errors::ApiError,
    models::{
        ChatCompletionChoice, ChatCompletionRequest, ChatCompletionResponse, ChatMessage, Role,
    },
};

/// Validate a chat-completions request and return a placeholder until providers are integrated.
#[utoipa::path(
    post,
    path = "/v1/chat/completions",
    request_body = ChatCompletionRequest,
    responses(
        (status = 200, description = "Validated placeholder completion", body = ChatCompletionResponse),
        (status = 400, description = "Invalid request", body = crate::errors::ErrorEnvelope),
        (status = 413, description = "Request body exceeds 1 MiB")
    )
)]
pub async fn chat_completions(
    payload: Result<Json<ChatCompletionRequest>, JsonRejection>,
) -> Result<Json<ChatCompletionResponse>, ApiError> {
    let Json(request) = payload.map_err(ApiError::from_json_rejection)?;
    request.validate()?;

    Ok(Json(ChatCompletionResponse {
        id: "chatcmpl-rustyrouter".to_owned(),
        object: "chat.completion",
        created: 0,
        model: request.model,
        choices: vec![ChatCompletionChoice {
            index: 0,
            message: ChatMessage {
                role: Role::Assistant,
                content: "Request validated. No model provider is configured yet.".to_owned(),
            },
            finish_reason: "stop",
        }],
    }))
}
