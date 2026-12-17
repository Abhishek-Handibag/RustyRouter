use axum::{
    extract::Request,
    http::header::AUTHORIZATION,
    middleware::Next,
    response::{IntoResponse, Response},
};
use ring::digest::{SHA256, digest};
use subtle::ConstantTimeEq;

use crate::errors::ApiError;

#[derive(Clone)]
pub struct GatewayAuth {
    expected_token_hash: Option<Vec<u8>>,
}

impl GatewayAuth {
    pub fn new(token: Option<&str>) -> Self {
        let expected_token_hash =
            token.map(|token| digest(&SHA256, token.as_bytes()).as_ref().to_vec());
        Self {
            expected_token_hash,
        }
    }
}

pub async fn require_bearer_token(
    axum::extract::State(auth): axum::extract::State<GatewayAuth>,
    request: Request,
    next: Next,
) -> Response {
    let Some(expected_hash) = auth.expected_token_hash.as_deref() else {
        return ApiError::gateway_auth_not_configured().into_response();
    };

    let mut authorization_headers = request.headers().get_all(AUTHORIZATION).iter();
    let Some(header) = authorization_headers.next() else {
        return ApiError::unauthorized().into_response();
    };
    if authorization_headers.next().is_some() {
        return ApiError::unauthorized().into_response();
    }

    let Ok(header) = header.to_str() else {
        return ApiError::unauthorized().into_response();
    };
    let Some((scheme, token)) = header.split_once(' ') else {
        return ApiError::unauthorized().into_response();
    };
    if !scheme.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token.contains(char::is_whitespace)
    {
        return ApiError::unauthorized().into_response();
    }

    let provided_hash = digest(&SHA256, token.as_bytes());
    if !bool::from(expected_hash.ct_eq(provided_hash.as_ref())) {
        return ApiError::unauthorized().into_response();
    }

    next.run(request).await
}
