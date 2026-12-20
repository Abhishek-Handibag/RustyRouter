use reqwest::{Client, StatusCode};
use serde_json::Value;
use std::time::Duration;

use crate::{config::Config, errors::ApiError, models::ChatCompletionRequest};

const CHAT_COMPLETIONS_URL: &str = "https://api.openai.com/v1/chat/completions";
const MAX_UPSTREAM_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct OpenAiProvider {
    client: Client,
    api_key: Option<String>,
    model: String,
    max_completion_tokens: u32,
}

impl OpenAiProvider {
    pub fn new(config: Config) -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self {
            client,
            api_key: config.openai_api_key,
            model: config.openai_model,
            max_completion_tokens: config.max_completion_tokens,
        })
    }

    pub fn model_name(&self) -> &str {
        &self.model
    }

    pub async fn chat_completion(
        &self,
        request: &ChatCompletionRequest,
    ) -> Result<Value, ApiError> {
        let mut response = self.send_completion(request).await?;

        if response
            .content_length()
            .is_some_and(|length| length > MAX_UPSTREAM_RESPONSE_BYTES as u64)
        {
            return Err(ApiError::upstream_error());
        }

        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(map_transport_error)? {
            if body.len().saturating_add(chunk.len()) > MAX_UPSTREAM_RESPONSE_BYTES {
                return Err(ApiError::upstream_error());
            }
            body.extend_from_slice(&chunk);
        }

        serde_json::from_slice(&body).map_err(|_| ApiError::upstream_error())
    }

    pub async fn chat_completion_stream(
        &self,
        request: &ChatCompletionRequest,
    ) -> Result<reqwest::Response, ApiError> {
        self.send_completion(request).await
    }

    async fn send_completion(
        &self,
        request: &ChatCompletionRequest,
    ) -> Result<reqwest::Response, ApiError> {
        let completion_token_limit = request.completion_token_limit(self.max_completion_tokens)?;
        let api_key = self
            .api_key
            .as_deref()
            .ok_or_else(ApiError::provider_not_configured)?;

        let mut payload = serde_json::to_value(request).map_err(|_| ApiError::upstream_error())?;
        let object = payload
            .as_object_mut()
            .ok_or_else(ApiError::upstream_error)?;
        // The gateway's configured upstream model is used for all inbound model aliases.
        object.insert("model".to_owned(), Value::String(self.model.clone()));
        // Normalize the legacy alias and apply the gateway default/ceiling upstream.
        object.remove("max_tokens");
        object.insert(
            "max_completion_tokens".to_owned(),
            Value::from(completion_token_limit),
        );

        let response = self
            .client
            .post(CHAT_COMPLETIONS_URL)
            .bearer_auth(api_key)
            .json(&payload)
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    ApiError::provider_timeout()
                } else {
                    ApiError::upstream_error()
                }
            })?;

        let status = response.status();
        if !status.is_success() {
            tracing::warn!(upstream_status = %status, "OpenAI chat completion request failed");
            return Err(if status == StatusCode::TOO_MANY_REQUESTS {
                ApiError::provider_rate_limited()
            } else {
                ApiError::upstream_error()
            });
        }

        Ok(response)
    }
}

fn map_transport_error(error: reqwest::Error) -> ApiError {
    if error.is_timeout() {
        ApiError::provider_timeout()
    } else {
        ApiError::upstream_error()
    }
}
