use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

pub const MAX_MESSAGES: usize = 100;
pub const MAX_MODEL_LENGTH: usize = 256;
pub const MAX_CONTENT_LENGTH: usize = 32_000;

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct ChatCompletionRequest {
    /// Model identifier requested by the client.
    pub model: String,
    /// Conversation messages in order.
    pub messages: Vec<ChatMessage>,
    /// Return the completion as server-sent events when true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    /// Include provider token usage in the final stream chunk when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_options: Option<ChatCompletionStreamOptions>,
    /// Maximum tokens to generate. Requests above the configured gateway limit are rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_completion_tokens: Option<u32>,
    /// Provider-specific options accepted only when supported by the selected provider.
    #[serde(flatten)]
    #[schema(value_type = Object)]
    pub options: HashMap<String, Value>,
}

impl ChatCompletionRequest {
    pub fn validate(&self) -> Result<(), crate::errors::ApiError> {
        if self.model.trim().is_empty() || self.model.len() > MAX_MODEL_LENGTH {
            return Err(crate::errors::ApiError::invalid_request(
                "model must be non-empty and at most 256 bytes",
            ));
        }
        if self.messages.is_empty() {
            return Err(crate::errors::ApiError::invalid_request(
                "messages must contain at least one message",
            ));
        }
        if self.messages.len() > MAX_MESSAGES {
            return Err(crate::errors::ApiError::invalid_request(
                "messages may contain at most 100 entries",
            ));
        }
        if self.stream_options.as_ref().is_some_and(|options| {
            options.include_usage.unwrap_or(false) && !self.stream_requested()
        }) {
            return Err(crate::errors::ApiError::invalid_request(
                "stream_options.include_usage requires stream to be true",
            ));
        }
        for (index, message) in self.messages.iter().enumerate() {
            if message.content.len() > MAX_CONTENT_LENGTH {
                return Err(crate::errors::ApiError::invalid_request(format!(
                    "messages[{index}].content exceeds the 32000 byte limit"
                )));
            }
        }
        Ok(())
    }

    pub fn stream_requested(&self) -> bool {
        self.stream.unwrap_or(false)
    }

    pub fn include_stream_usage(&self) -> bool {
        self.stream_options
            .as_ref()
            .and_then(|options| options.include_usage)
            .unwrap_or(false)
    }

    pub fn completion_token_limit(
        &self,
        gateway_limit: u32,
    ) -> Result<u32, crate::errors::ApiError> {
        let legacy_limit = self.options.get("max_tokens");
        if self.max_completion_tokens.is_some() && legacy_limit.is_some() {
            return Err(crate::errors::ApiError::invalid_request(
                "provide only one of max_completion_tokens or max_tokens",
            ));
        }

        let requested_limit = if let Some(limit) = self.max_completion_tokens {
            Some(u64::from(limit))
        } else {
            legacy_limit
                .map(|value| {
                    value.as_u64().ok_or_else(|| {
                        crate::errors::ApiError::invalid_request(
                            "max_tokens must be a positive integer",
                        )
                    })
                })
                .transpose()?
        };

        let Some(requested_limit) = requested_limit else {
            return Ok(gateway_limit);
        };
        if requested_limit == 0 {
            return Err(crate::errors::ApiError::invalid_request(
                "completion token limit must be greater than zero",
            ));
        }
        if requested_limit > u64::from(gateway_limit) {
            return Err(crate::errors::ApiError::invalid_request(format!(
                "completion token limit cannot exceed the gateway maximum of {gateway_limit}"
            )));
        }

        Ok(requested_limit as u32)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChatCompletionStreamOptions {
    /// Include an additional final chunk containing request token usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_usage: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    Developer,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

#[derive(Serialize, ToSchema)]
pub struct ChatCompletionResponse {
    pub id: String,
    pub object: &'static str,
    pub created: u64,
    pub model: String,
    pub choices: Vec<ChatCompletionChoice>,
    /// Normalized input, output, and total token counts when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<CompletionUsage>,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct CompletionUsage {
    /// Tokens in the conversation input.
    pub prompt_tokens: u64,
    /// Tokens generated by the model.
    pub completion_tokens: u64,
    /// Total provider-reported input and output tokens.
    pub total_tokens: u64,
}

#[derive(Serialize, ToSchema)]
pub struct ChatCompletionChoice {
    pub index: u32,
    pub message: ChatMessage,
    pub finish_reason: &'static str,
}

#[derive(Serialize, ToSchema)]
pub struct ModelList {
    pub object: &'static str,
    pub data: Vec<Model>,
}

#[derive(Serialize, ToSchema)]
pub struct Model {
    pub id: String,
    pub object: &'static str,
    pub created: u64,
    pub owned_by: &'static str,
}

#[cfg(test)]
mod tests {
    use axum::{http::StatusCode, response::IntoResponse};
    use serde_json::{Value, from_value, json};

    use super::ChatCompletionRequest;

    fn request(value: Value) -> ChatCompletionRequest {
        from_value(value).expect("fixture should match the chat request schema")
    }

    fn error_status(error: crate::errors::ApiError) -> StatusCode {
        error.into_response().status()
    }

    fn successful_limit(result: Result<u32, crate::errors::ApiError>) -> u32 {
        match result {
            Ok(limit) => limit,
            Err(error) => panic!("expected a valid token limit, got {}", error_status(error)),
        }
    }

    #[test]
    fn completion_token_limit_uses_default_and_legacy_alias() {
        let default = request(json!({
            "model": "alias",
            "messages": [{"role": "user", "content": "hello"}]
        }));
        assert_eq!(successful_limit(default.completion_token_limit(4096)), 4096);

        let legacy = request(json!({
            "model": "alias",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 32
        }));
        assert_eq!(successful_limit(legacy.completion_token_limit(4096)), 32);
    }

    #[test]
    fn completion_token_limit_rejects_conflicts_zero_and_over_limit() {
        let both = request(json!({
            "model": "alias",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 32,
            "max_completion_tokens": 32
        }));
        assert_eq!(
            error_status(both.completion_token_limit(4096).unwrap_err()),
            StatusCode::BAD_REQUEST
        );

        let zero = request(json!({
            "model": "alias",
            "messages": [{"role": "user", "content": "hello"}],
            "max_completion_tokens": 0
        }));
        assert_eq!(
            error_status(zero.completion_token_limit(4096).unwrap_err()),
            StatusCode::BAD_REQUEST
        );

        let over_limit = request(json!({
            "model": "alias",
            "messages": [{"role": "user", "content": "hello"}],
            "max_completion_tokens": 4097
        }));
        assert_eq!(
            error_status(over_limit.completion_token_limit(4096).unwrap_err()),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn invalid_json_types_and_message_limits_are_rejected() {
        assert!(
            from_value::<ChatCompletionRequest>(json!({
                "model": "alias",
                "messages": [{"role": "user", "content": 42}]
            }))
            .is_err()
        );

        assert!(
            from_value::<ChatCompletionRequest>(json!({
                "model": "alias",
                "messages": [{"role": "developer-ish", "content": "hello"}]
            }))
            .is_err()
        );

        let no_messages = request(json!({"model": "alias", "messages": []}));
        assert_eq!(
            error_status(no_messages.validate().unwrap_err()),
            StatusCode::BAD_REQUEST
        );

        let too_many_messages = request(json!({
            "model": "alias",
            "messages": (0..101).map(|_| json!({"role": "user", "content": "x"})).collect::<Vec<_>>()
        }));
        assert_eq!(
            error_status(too_many_messages.validate().unwrap_err()),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn stream_usage_requires_streaming() {
        let invalid = request(json!({
            "model": "alias",
            "messages": [{"role": "user", "content": "hello"}],
            "stream_options": {"include_usage": true}
        }));
        assert_eq!(
            error_status(invalid.validate().unwrap_err()),
            StatusCode::BAD_REQUEST
        );

        let valid = request(json!({
            "model": "alias",
            "messages": [{"role": "user", "content": "hello"}],
            "stream": true,
            "stream_options": {"include_usage": true}
        }));
        assert!(valid.validate().is_ok());
    }
}
