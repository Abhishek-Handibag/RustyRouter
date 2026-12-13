use axum::{
    Json, Router,
    extract::DefaultBodyLimit,
    extract::rejection::JsonRejection,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use tracing_subscriber::EnvFilter;

const MAX_MESSAGES: usize = 100;
const MAX_MODEL_LENGTH: usize = 256;
const MAX_CONTENT_LENGTH: usize = 32_000;

#[tokio::main]
async fn main() -> Result<(), std::io::Error> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let app = Router::new()
        .route("/health", get(health))
        .route("/v1/chat/completions", post(chat_completions))
        .layer(DefaultBodyLimit::max(1024 * 1024));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
    tracing::info!("RustyRouter is running on port 8080");
    axum::serve(listener, app).await
}

async fn health() -> &'static str {
    "RustyRouter is healthy!"
}

async fn chat_completions(
    payload: Result<Json<ChatCompletionRequest>, JsonRejection>,
) -> Result<Json<ChatCompletionResponse>, ApiError> {
    let Json(request) = payload.map_err(ApiError::from_json_rejection)?;
    request.validate()?;

    // This endpoint currently validates the API contract; provider execution is a later step.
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

#[derive(Debug, Deserialize)]
struct ChatCompletionRequest {
    model: String,
    messages: Vec<ChatMessage>,
}

impl ChatCompletionRequest {
    fn validate(&self) -> Result<(), ApiError> {
        if self.model.trim().is_empty() || self.model.len() > MAX_MODEL_LENGTH {
            return Err(ApiError::invalid_request("model must be non-empty and at most 256 bytes"));
        }
        if self.messages.is_empty() {
            return Err(ApiError::invalid_request("messages must contain at least one message"));
        }
        if self.messages.len() > MAX_MESSAGES {
            return Err(ApiError::invalid_request("messages may contain at most 100 entries"));
        }
        for (index, message) in self.messages.iter().enumerate() {
            if message.content.len() > MAX_CONTENT_LENGTH {
                return Err(ApiError::invalid_request(format!(
                    "messages[{index}].content exceeds the 32000 byte limit"
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    System,
    Developer,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct ChatMessage {
    role: Role,
    content: String,
}

#[derive(Serialize)]
struct ChatCompletionResponse {
    id: String,
    object: &'static str,
    created: u64,
    model: String,
    choices: Vec<ChatCompletionChoice>,
}

#[derive(Serialize)]
struct ChatCompletionChoice {
    index: u32,
    message: ChatMessage,
    finish_reason: &'static str,
}

struct ApiError {
    status: StatusCode,
    message: String,
    error_type: &'static str,
}

impl ApiError {
    fn invalid_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
            error_type: "invalid_request_error",
        }
    }

    fn from_json_rejection(rejection: JsonRejection) -> Self {
        let status = rejection.status();
        // Do not include parser details or request bytes in the public response.
        Self {
            status,
            message: "Request body must be valid JSON matching the chat completions schema".into(),
            error_type: "invalid_request_error",
        }
    }
}

#[derive(Serialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Serialize)]
struct ErrorBody {
    message: String,
    #[serde(rename = "type")]
    error_type: &'static str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorEnvelope {
                error: ErrorBody {
                    message: self.message,
                    error_type: self.error_type,
                },
            }),
        )
            .into_response()
    }
}
