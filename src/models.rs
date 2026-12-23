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
