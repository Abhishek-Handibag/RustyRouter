use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

use crate::{
    errors::{ErrorBody, ErrorEnvelope},
    handlers,
    models::{
        ChatCompletionChoice, ChatCompletionRequest, ChatCompletionResponse,
        ChatCompletionStreamOptions, ChatMessage, CompletionUsage, Role,
    },
};

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::health::health,
        handlers::chat_completions::chat_completions,
        handlers::models::list_models,
        handlers::models::get_model
    ),
    modifiers(&BearerAuthAddon),
    components(schemas(
        ChatCompletionRequest,
        ChatCompletionStreamOptions,
        ChatMessage,
        Role,
        ChatCompletionResponse,
        ChatCompletionChoice,
        CompletionUsage,
        ErrorEnvelope,
        ErrorBody,
        crate::models::ModelList,
        crate::models::Model
    )),
    info(
        title = "RustyRouter API",
        version = "0.1.0",
        description = "OpenAI-compatible LLM gateway API"
    )
)]
pub struct ApiDoc;

struct BearerAuthAddon;

impl Modify for BearerAuthAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                "gateway_bearer",
                SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
            );
    }
}
