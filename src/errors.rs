use axum::{
    Json,
    extract::rejection::JsonRejection,
    http::{
        StatusCode,
        header::{HeaderValue, WWW_AUTHENTICATE},
    },
    response::{IntoResponse, Response},
};
use serde::Serialize;
use utoipa::ToSchema;

pub struct ApiError {
    status: StatusCode,
    message: String,
    error_type: &'static str,
}

impl ApiError {
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
            error_type: "invalid_request_error",
        }
    }

    pub fn from_json_rejection(rejection: JsonRejection) -> Self {
        // Keep the gateway's client error contract stable across Axum versions.
        // The configured body limit remains a distinct 413 response.
        let status = if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            StatusCode::PAYLOAD_TOO_LARGE
        } else {
            StatusCode::BAD_REQUEST
        };
        Self {
            status,
            message: "Request body must be valid JSON matching the chat completions schema".into(),
            error_type: "invalid_request_error",
        }
    }

    pub fn provider_not_configured() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: "The selected provider is not configured".into(),
            error_type: "service_unavailable_error",
        }
    }

    pub fn gateway_auth_not_configured() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: "Gateway authentication is not configured".into(),
            error_type: "service_unavailable_error",
        }
    }

    pub fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: "A valid bearer token is required".into(),
            error_type: "authentication_error",
        }
    }

    pub fn model_not_found() -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: "The requested model is not available through this gateway".into(),
            error_type: "invalid_request_error",
        }
    }

    pub fn provider_rate_limited() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: "The upstream provider is temporarily rate limited".into(),
            error_type: "service_unavailable_error",
        }
    }

    pub fn provider_timeout() -> Self {
        Self {
            status: StatusCode::GATEWAY_TIMEOUT,
            message: "The upstream provider timed out".into(),
            error_type: "gateway_timeout_error",
        }
    }

    pub fn upstream_error() -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            message: "The upstream provider returned an invalid response or could not be reached"
                .into(),
            error_type: "upstream_error",
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

#[derive(Serialize, ToSchema)]
pub struct ErrorBody {
    pub message: String,
    #[serde(rename = "type")]
    pub error_type: &'static str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let unauthorized = self.status == StatusCode::UNAUTHORIZED;
        let mut response = (
            self.status,
            Json(ErrorEnvelope {
                error: ErrorBody {
                    message: self.message,
                    error_type: self.error_type,
                },
            }),
        )
            .into_response();
        if unauthorized {
            response
                .headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}
