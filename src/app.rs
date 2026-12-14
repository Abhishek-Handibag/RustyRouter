use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};
use utoipa_swagger_ui::SwaggerUi;

use crate::{
    handlers::{chat_completions, health},
    openapi::ApiDoc,
    providers::openai::OpenAiProvider,
};
use utoipa::OpenApi;

pub fn router(provider: OpenAiProvider) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/chat/completions", post(chat_completions))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .merge(SwaggerUi::new("/swagger-ui").url("/api-doc/openapi.json", ApiDoc::openapi()))
        .with_state(provider)
}
