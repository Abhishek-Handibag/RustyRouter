use utoipa::OpenApi;

use crate::{
    errors::{ErrorBody, ErrorEnvelope},
    handlers,
    models::{
        ChatCompletionChoice, ChatCompletionRequest, ChatCompletionResponse, ChatMessage, Role,
    },
};

#[derive(OpenApi)]
#[openapi(
    paths(handlers::health::health, handlers::chat_completions::chat_completions),
    components(schemas(
        ChatCompletionRequest,
        ChatMessage,
        Role,
        ChatCompletionResponse,
        ChatCompletionChoice,
        ErrorEnvelope,
        ErrorBody
    )),
    info(
        title = "RustyRouter API",
        version = "0.1.0",
        description = "OpenAI-compatible LLM gateway API"
    )
)]
pub struct ApiDoc;
