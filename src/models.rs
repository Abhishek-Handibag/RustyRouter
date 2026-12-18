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
    /// Other OpenAI Chat Completions options are passed through to the provider.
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
