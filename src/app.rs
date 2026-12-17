use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware::from_fn_with_state,
    routing::{get, post},
};
use utoipa_swagger_ui::SwaggerUi;

use crate::{
    handlers::{chat_completions, health},
    middleware::auth::{GatewayAuth, require_bearer_token},
    openapi::ApiDoc,
    providers::openai::OpenAiProvider,
};
use utoipa::OpenApi;

pub fn router(provider: OpenAiProvider, gateway_auth: GatewayAuth) -> Router {
    let protected_chat_routes = Router::new()
        .route("/v1/chat/completions", post(chat_completions))
        .route_layer(from_fn_with_state(gateway_auth, require_bearer_token));

    Router::new()
        .route("/health", get(health))
        .merge(protected_chat_routes)
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .merge(SwaggerUi::new("/swagger-ui").url("/api-doc/openapi.json", ApiDoc::openapi()))
        .with_state(provider)
}
