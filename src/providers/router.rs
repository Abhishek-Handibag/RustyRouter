use futures_util::TryStreamExt;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use std::{io, time::Duration};

use crate::{
    config::Config,
    errors::ApiError,
    models::ChatCompletionRequest,
    observability::{log_completion_usage, meter_stream, normalize_completion_usage},
    providers::{ProviderStream, anthropic::AnthropicProvider},
};

const OPENAI_CHAT_COMPLETIONS_URL: &str = "https://api.openai.com/v1/chat/completions";
const GEMINI_CHAT_COMPLETIONS_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
const MAX_UPSTREAM_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct ProviderRouter {
    client: Client,
    openai: ProviderConfig,
    gemini: Option<ProviderConfig>,
    anthropic: Option<AnthropicProvider>,
    max_completion_tokens: u32,
}

#[derive(Clone)]
struct ProviderConfig {
    name: &'static str,
    api_key: Option<String>,
    model: String,
    endpoint: &'static str,
}

enum SelectedProvider<'a> {
    Compatible(&'a ProviderConfig),
    Anthropic(&'a AnthropicProvider),
}

impl ProviderRouter {
    pub fn new(config: Config) -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(90))
            .build()?;
        let anthropic = config.anthropic_model.map(|model| {
            AnthropicProvider::new(
                client.clone(),
                config.anthropic_api_key,
                model,
                config.max_completion_tokens,
            )
        });

        Ok(Self {
            client,
            openai: ProviderConfig {
                name: "openai",
                api_key: config.openai_api_key,
                model: config.openai_model,
                endpoint: OPENAI_CHAT_COMPLETIONS_URL,
            },
            gemini: config.gemini_model.map(|model| ProviderConfig {
                name: "gemini",
                api_key: config.gemini_api_key,
                model,
                endpoint: GEMINI_CHAT_COMPLETIONS_URL,
            }),
            anthropic,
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
            .filter(|provider| provider.is_configured())
        {
            models.push((format!("anthropic/{}", provider.model_name()), "anthropic"));
        }
        models
    }

    pub async fn chat_completion(
        &self,
        request: &ChatCompletionRequest,
        request_id: &str,
    ) -> Result<Value, ApiError> {
        let (provider_name, model, mut response) = match self.select_provider(&request.model)? {
            SelectedProvider::Compatible(provider) => {
                let mut response = self.send_compatible(request, provider, false).await?;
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

                let response =
                    serde_json::from_slice(&body).map_err(|_| ApiError::upstream_error())?;
                (provider.name, provider.model.as_str(), response)
            }
            SelectedProvider::Anthropic(provider) => (
                "anthropic",
                provider.model_name(),
                provider.chat_completion(request).await?,
            ),
        };
        let usage = normalize_completion_usage(&mut response);
        log_completion_usage(request_id, provider_name, model, usage, true);
        Ok(response)
    }

    pub async fn chat_completion_stream(
        &self,
        request: &ChatCompletionRequest,
        request_id: String,
    ) -> Result<ProviderStream, ApiError> {
        let (stream, provider_name, model) = match self.select_provider(&request.model)? {
            SelectedProvider::Compatible(provider) => {
                let response = self.send_compatible(request, provider, true).await?;
                let stream = response.bytes_stream().map_err(io::Error::other);
                (
                    Box::pin(stream) as ProviderStream,
                    provider.name,
                    provider.model.clone(),
                )
            }
            SelectedProvider::Anthropic(provider) => (
                provider.chat_completion_stream(request).await?,
                "anthropic",
                provider.model_name().to_owned(),
            ),
        };
        Ok(meter_stream(
            stream,
            request_id,
            provider_name,
            model,
            request.include_stream_usage(),
        ))
    }

    fn select_provider(&self, requested_model: &str) -> Result<SelectedProvider<'_>, ApiError> {
        let Some((provider_name, model_alias)) = requested_model.split_once('/') else {
            return Ok(SelectedProvider::Compatible(&self.openai));
        };

        let (provider, configured_model) = match provider_name {
            "openai" => (
                SelectedProvider::Compatible(&self.openai),
                self.openai.model.as_str(),
            ),
            "gemini" => {
                let provider = self
                    .gemini
                    .as_ref()
                    .ok_or_else(ApiError::provider_not_configured)?;
                (
                    SelectedProvider::Compatible(provider),
                    provider.model.as_str(),
                )
            }
            "anthropic" => {
                let provider = self
                    .anthropic
                    .as_ref()
                    .ok_or_else(ApiError::provider_not_configured)?;
                (SelectedProvider::Anthropic(provider), provider.model_name())
            }
            _ => {
                return Err(ApiError::invalid_request(
                    "model must use a configured provider prefix",
                ));
            }
        };
        if model_alias.is_empty() || model_alias != configured_model {
            return Err(ApiError::invalid_request(
                "model is not configured for the selected provider",
            ));
        }
        Ok(provider)
    }

    async fn send_compatible(
        &self,
        request: &ChatCompletionRequest,
        provider: &ProviderConfig,
        streaming: bool,
    ) -> Result<reqwest::Response, ApiError> {
        let completion_token_limit = request.completion_token_limit(self.max_completion_tokens)?;
        let api_key = provider
            .api_key
            .as_deref()
            .ok_or_else(ApiError::provider_not_configured)?;

        let mut payload = serde_json::to_value(request).map_err(|_| ApiError::upstream_error())?;
        let object = payload
            .as_object_mut()
            .ok_or_else(ApiError::upstream_error)?;
        object.insert("model".to_owned(), Value::String(provider.model.clone()));
        object.remove("max_tokens");
        object.insert(
            "max_completion_tokens".to_owned(),
            Value::from(completion_token_limit),
        );
        if streaming {
            let mut stream_options = object
                .get("stream_options")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            stream_options.insert("include_usage".to_owned(), Value::Bool(true));
            object.insert("stream_options".to_owned(), Value::Object(stream_options));
        }

        let response = self
            .client
            .post(provider.endpoint)
            .bearer_auth(api_key)
            .json(&payload)
            .send()
            .await
            .map_err(map_transport_error)?;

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
