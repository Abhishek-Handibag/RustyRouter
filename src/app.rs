use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware::from_fn_with_state,
    routing::{get, post},
};
use utoipa_swagger_ui::SwaggerUi;

use crate::{
    handlers::{chat_completions, get_model, health, list_models},
    middleware::auth::{GatewayAuth, require_bearer_token},
    openapi::ApiDoc,
    providers::router::ProviderRouter,
};
use utoipa::OpenApi;

pub fn router(
    provider: ProviderRouter,
    gateway_auth: GatewayAuth,
    max_request_body_bytes: usize,
) -> Router {
    let protected_chat_routes = Router::new()
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/models", get(list_models))
        .route("/v1/models/{model_id}", get(get_model))
        .route_layer(from_fn_with_state(gateway_auth, require_bearer_token));

    Router::new()
        .route("/health", get(health))
        .merge(protected_chat_routes)
        .layer(DefaultBodyLimit::max(max_request_body_bytes))
        .merge(SwaggerUi::new("/swagger-ui").url("/api-doc/openapi.json", ApiDoc::openapi()))
        .with_state(provider)
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::Body,
        http::{
            HeaderValue, Request, StatusCode,
            header::{AUTHORIZATION, CONTENT_TYPE},
        },
    };
    use tower::ServiceExt;

    use crate::{
        config::{Config, RuntimeConfig},
        limits::DEFAULT_REQUEST_BODY_LIMIT_BYTES,
        middleware::auth::GatewayAuth,
        providers::router::ProviderRouter,
    };

    use super::router;

    const TEST_TOKEN: &str = "rusty-router-test-token-with-32-bytes-minimum";
    const TEST_AUTHORIZATION: &str = "Bearer rusty-router-test-token-with-32-bytes-minimum";

    fn test_router(gateway_token: Option<&str>) -> Router {
        test_router_with_body_limit(gateway_token, DEFAULT_REQUEST_BODY_LIMIT_BYTES)
    }

    fn test_router_with_body_limit(
        gateway_token: Option<&str>,
        max_request_body_bytes: usize,
    ) -> Router {
        let provider = ProviderRouter::new(Config {
            runtime: RuntimeConfig::default(),
            gateway_api_key: gateway_token.map(str::to_owned),
            openai_api_key: None,
            openai_model: "test-model".to_owned(),
            gemini_api_key: None,
            gemini_model: None,
            anthropic_api_key: None,
            anthropic_model: None,
            max_completion_tokens: 4096,
        })
        .expect("test HTTP client should initialize");
        router(
            provider,
            GatewayAuth::new(gateway_token),
            max_request_body_bytes,
        )
    }

    async fn post_chat(app: Router, authorization: Option<&str>, body: Body) -> StatusCode {
        post_chat_with_content_type(app, authorization, Some("application/json"), body).await
    }

    async fn post_chat_with_content_type(
        app: Router,
        authorization: Option<&str>,
        content_type: Option<&str>,
        body: Body,
    ) -> StatusCode {
        let mut builder = Request::builder()
            .method("POST")
            .uri("/v1/chat/completions");
        if let Some(content_type) = content_type {
            builder = builder.header(CONTENT_TYPE, content_type);
        }
        let mut request = builder.body(body).expect("test request should build");
        if let Some(authorization) = authorization {
            request.headers_mut().insert(
                axum::http::header::AUTHORIZATION,
                authorization.parse().expect("header should be valid"),
            );
        }
        app.oneshot(request)
            .await
            .expect("router response should be infallible")
            .status()
    }

    #[tokio::test]
    async fn chat_route_requires_a_single_valid_bearer_token() {
        let body =
            || Body::from(r#"{"model":"default","messages":[{"role":"user","content":"hello"}]}"#);

        assert_eq!(
            post_chat(test_router(Some(TEST_TOKEN)), None, body()).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            post_chat(
                test_router(Some(TEST_TOKEN)),
                Some("Basic wrong-token"),
                body()
            )
            .await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            post_chat(
                test_router(Some(TEST_TOKEN)),
                Some("Bearer not-the-gateway-token"),
                body()
            )
            .await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            post_chat(
                test_router(Some(TEST_TOKEN)),
                Some(TEST_AUTHORIZATION),
                body()
            )
            .await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            post_chat(test_router(None), None, body()).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn duplicate_authorization_headers_are_rejected() {
        let mut request = Request::builder()
            .method("POST")
            .uri("/v1/chat/completions")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"model":"default","messages":[{"role":"user","content":"hello"}]}"#,
            ))
            .expect("test request should build");
        request
            .headers_mut()
            .append(AUTHORIZATION, HeaderValue::from_static(TEST_AUTHORIZATION));
        request
            .headers_mut()
            .append(AUTHORIZATION, HeaderValue::from_static(TEST_AUTHORIZATION));

        let response = test_router(Some(TEST_TOKEN))
            .oneshot(request)
            .await
            .expect("router response should be infallible");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn malformed_and_schema_invalid_json_return_bad_request() {
        assert_eq!(
            post_chat(
                test_router(Some(TEST_TOKEN)),
                Some(TEST_AUTHORIZATION),
                Body::from("{"),
            )
            .await,
            StatusCode::BAD_REQUEST
        );

        assert_eq!(
            post_chat_with_content_type(
                test_router(Some(TEST_TOKEN)),
                Some(TEST_AUTHORIZATION),
                None,
                Body::from(
                    r#"{"model":"default","messages":[{"role":"user","content":"hello"}]}"#,
                ),
            )
            .await,
            StatusCode::BAD_REQUEST
        );

        assert_eq!(
            post_chat(
                test_router(Some(TEST_TOKEN)),
                Some(TEST_AUTHORIZATION),
                Body::from(r#"{"model":17,"messages":[{"role":"user","content":"hello"}]}"#,),
            )
            .await,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn oversized_request_body_keeps_payload_too_large_status() {
        assert_eq!(
            post_chat(
                test_router(Some(TEST_TOKEN)),
                Some(TEST_AUTHORIZATION),
                Body::from(vec![b'a'; DEFAULT_REQUEST_BODY_LIMIT_BYTES + 1]),
            )
            .await,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    #[tokio::test]
    async fn configured_request_body_limit_is_applied() {
        assert_eq!(
            post_chat(
                test_router_with_body_limit(Some(TEST_TOKEN), 64),
                Some(TEST_AUTHORIZATION),
                Body::from(
                    r#"{"model":"default","messages":[{"role":"user","content":"this request is larger than sixty-four bytes"}]}"#,
                ),
            )
            .await,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }
}
