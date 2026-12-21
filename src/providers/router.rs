use reqwest::{Client, StatusCode};
use serde_json::Value;
use std::time::Duration;

use crate::{config::Config, errors::ApiError, models::ChatCompletionRequest};

const CHAT_COMPLETIONS_URL: &str = "https://api.openai.com/v1/chat/completions";
const GEMINI_CHAT_COMPLETIONS_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
const ANTHROPIC_CHAT_COMPLETIONS_URL: &str = "https://api.anthropic.com/v1/chat/completions";
const MAX_UPSTREAM_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct ProviderRouter {
    client: Client,
    openai: ProviderConfig,
    gemini: Option<ProviderConfig>,
    anthropic: Option<ProviderConfig>,
    max_completion_tokens: u32,
}

#[derive(Clone)]
struct ProviderConfig {
    name: &'static str,
    api_key: Option<String>,
    model: String,
    endpoint: &'static str,
}

impl ProviderRouter {
    pub fn new(config: Config) -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self {
            client,
            openai: ProviderConfig {
                name: "openai",
                api_key: config.openai_api_key,
                model: config.openai_model,
                endpoint: CHAT_COMPLETIONS_URL,
            },
            gemini: config.gemini_model.map(|model| ProviderConfig {
                name: "gemini",
                api_key: config.gemini_api_key,
                model,
                endpoint: GEMINI_CHAT_COMPLETIONS_URL,
            }),
            anthropic: config.anthropic_model.map(|model| ProviderConfig {
                name: "anthropic",
                api_key: config.anthropic_api_key,
                model,
                endpoint: ANTHROPIC_CHAT_COMPLETIONS_URL,
            }),
            max_completion_tokens: config.max_completion_tokens,
        })
    }

    pub fn available_models(&self) -> Vec<(String, &'static str)> {
        let mut models = Vec::new();
        if self.openai.api_key.is_some() {
            models.push((self.openai.model.clone(), "openai"));
        }
        if let Some(provider) = self
            .gemini
            .as_ref()
            .filter(|provider| provider.api_key.is_some())
        {
            models.push((format!("gemini/{}", provider.model), "google"));
        }
        if let Some(provider) = self
            .anthropic
            .as_ref()
            .filter(|provider| provider.api_key.is_some())
        {
            models.push((format!("anthropic/{}", provider.model), "anthropic"));
        }
        models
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
        let (provider, model_alias, provider_prefixed) = match request.model.split_once('/') {
            Some(("openai", alias)) if !alias.is_empty() => (&self.openai, alias, true),
            Some(("gemini", alias)) if !alias.is_empty() => (
                self.gemini
                    .as_ref()
                    .ok_or_else(ApiError::provider_not_configured)?,
                alias,
                true,
            ),
            Some(("anthropic", alias)) if !alias.is_empty() => (
                self.anthropic
                    .as_ref()
                    .ok_or_else(ApiError::provider_not_configured)?,
                alias,
                true,
            ),
            Some(_) => {
                return Err(ApiError::invalid_request(
                    "model must use a configured provider prefix",
                ));
            }
            None => (&self.openai, request.model.as_str(), false),
        };
        if provider_prefixed && model_alias != provider.model {
            return Err(ApiError::invalid_request(
                "model is not configured for the selected provider",
            ));
        }
        let api_key = provider
            .api_key
            .as_deref()
            .ok_or_else(ApiError::provider_not_configured)?;

        let mut payload = serde_json::to_value(request).map_err(|_| ApiError::upstream_error())?;
        let object = payload
            .as_object_mut()
            .ok_or_else(ApiError::upstream_error)?;
        // The gateway's configured upstream model is used for all inbound model aliases.
        object.insert("model".to_owned(), Value::String(provider.model.clone()));
        // Normalize the legacy alias and apply the gateway default/ceiling upstream.
        object.remove("max_tokens");
        object.insert(
            "max_completion_tokens".to_owned(),
            Value::from(completion_token_limit),
        );

        let response = self
            .client
            .post(provider.endpoint)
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
            tracing::warn!(
                upstream_provider = provider.name,
                upstream_status = %status,
                "Provider chat completion request failed"
            );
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
