use crate::{
    errors::ApiError, models::ChatCompletionRequest, observability::new_request_id,
    providers::router::ProviderRouter,
};
use axum::{
    Json,
    body::Body,
    extract::{State, rejection::JsonRejection},
    http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderName, HeaderValue},
    response::{IntoResponse, Response},
};

/// Validate and forward a chat-completions request to its configured provider.
#[utoipa::path(
    post,
    path = "/v1/chat/completions",
    security(("gateway_bearer" = [])),
    request_body = ChatCompletionRequest,
    responses(
        (status = 200, description = "JSON completion or server-sent event stream", headers(
            ("x-request-id" = String, description = "Gateway-generated request ID for correlating usage logs")
        ), content(
            (crate::models::ChatCompletionResponse = "application/json"),
            (String = "text/event-stream")
        )),
        (status = 400, description = "Invalid request", body = crate::errors::ErrorEnvelope),
        (status = 401, description = "Missing or invalid bearer token", body = crate::errors::ErrorEnvelope),
        (status = 413, description = "Request body exceeds the configured limit (1 MiB by default)"),
        (status = 502, description = "Upstream provider error"),
        (status = 503, description = "Gateway authentication or provider is not configured, or provider is rate limited"),
        (status = 504, description = "Upstream provider timeout")
    )
)]
pub async fn chat_completions(
    State(provider): State<ProviderRouter>,
    payload: Result<Json<ChatCompletionRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = payload.map_err(ApiError::from_json_rejection)?;
    request.validate()?;
    let request_id = new_request_id();

    if request.stream_requested() {
        let upstream = provider
            .chat_completion_stream(&request, request_id.clone())
            .await?;
        let mut response = Response::new(Body::from_stream(upstream));
        response.headers_mut().insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        response.headers_mut().insert(
            CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-transform"),
        );
        response.headers_mut().insert(
            HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        );
        response.headers_mut().insert(
            HeaderName::from_static("x-request-id"),
            HeaderValue::from_str(&request_id).map_err(|_| ApiError::upstream_error())?,
        );
        return Ok(response);
    }

    let completion = provider.chat_completion(&request, &request_id).await?;
    let mut response = Json(completion).into_response();
    response.headers_mut().insert(
        HeaderName::from_static("x-request-id"),
        HeaderValue::from_str(&request_id).map_err(|_| ApiError::upstream_error())?,
    );
    Ok(response)
}
