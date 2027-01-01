use futures_util::TryStreamExt;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use std::io;

use crate::{
    config::Config,
    errors::ApiError,
    limits::{declared_size_exceeds, would_exceed_limit},
    models::ChatCompletionRequest,
    observability::{log_completion_usage, meter_stream, normalize_completion_usage},
    providers::{
        ProviderStream,
        anthropic::AnthropicProvider,
        capabilities::{
            CompletionTokenMapping, GEMINI_CAPABILITIES, OPENAI_CAPABILITIES, ProviderCapabilities,
        },
    },
};

const OPENAI_CHAT_COMPLETIONS_URL: &str = "https://api.openai.com/v1/chat/completions";
const GEMINI_CHAT_COMPLETIONS_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
#[derive(Clone)]
pub struct ProviderRouter {
    client: Client,
    openai: ProviderConfig,
    gemini: Option<ProviderConfig>,
    anthropic: Option<AnthropicProvider>,
    max_completion_tokens: u32,
    max_upstream_response_bytes: usize,
    max_sse_frame_bytes: usize,
}

#[derive(Clone)]
struct ProviderConfig {
    capabilities: &'static ProviderCapabilities,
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
        let runtime = config.runtime.clone();
        let client = Client::builder()
            .connect_timeout(runtime.upstream_connect_timeout)
            .timeout(runtime.upstream_request_timeout)
            .build()?;
        let anthropic = config.anthropic_model.map(|model| {
            AnthropicProvider::new(
                client.clone(),
                config.anthropic_api_key,
                model,
                config.max_completion_tokens,
                runtime.max_upstream_response_bytes,
            )
        });

        Ok(Self {
            client,
            openai: ProviderConfig {
                capabilities: &OPENAI_CAPABILITIES,
                api_key: config.openai_api_key,
                model: config.openai_model,
                endpoint: OPENAI_CHAT_COMPLETIONS_URL,
            },
            gemini: config.gemini_model.map(|model| ProviderConfig {
                capabilities: &GEMINI_CAPABILITIES,
                api_key: config.gemini_api_key,
                model,
                endpoint: GEMINI_CHAT_COMPLETIONS_URL,
            }),
            anthropic,
            max_completion_tokens: config.max_completion_tokens,
            max_upstream_response_bytes: runtime.max_upstream_response_bytes,
            max_sse_frame_bytes: runtime.max_sse_frame_bytes,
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
                if declared_size_exceeds(
                    response.content_length(),
                    self.max_upstream_response_bytes,
                ) {
                    return Err(ApiError::upstream_error());
                }

                let mut body = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(map_transport_error)? {
                    if would_exceed_limit(body.len(), chunk.len(), self.max_upstream_response_bytes)
                    {
                        return Err(ApiError::upstream_error());
                    }
                    body.extend_from_slice(&chunk);
                }

                let response =
                    serde_json::from_slice(&body).map_err(|_| ApiError::upstream_error())?;
                (
                    provider.capabilities.name,
                    provider.model.as_str(),
                    response,
                )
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
                    provider.capabilities.name,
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
            self.max_sse_frame_bytes,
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
        if streaming && !provider.capabilities.supports_streaming {
            return Err(ApiError::invalid_request(
                "streaming is not supported by the selected provider",
            ));
        }
        if let Some(field) = request
            .options
            .keys()
            .find(|field| !provider.capabilities.allows_request_option(field))
        {
            return Err(ApiError::invalid_request(format!(
                "request option '{field}' is not supported by the selected provider"
            )));
        }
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
        apply_completion_token_limit(
            object,
            provider.capabilities.completion_token_mapping,
            completion_token_limit,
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
                upstream_provider = provider.capabilities.name,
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

fn apply_completion_token_limit(
    object: &mut serde_json::Map<String, Value>,
    mapping: CompletionTokenMapping,
    limit: u32,
) {
    let parameter_name = match mapping {
        CompletionTokenMapping::OpenAiEither if object.contains_key("max_tokens") => "max_tokens",
        CompletionTokenMapping::OpenAiEither => "max_completion_tokens",
        CompletionTokenMapping::MaxTokens => "max_tokens",
    };
    object.remove("max_tokens");
    object.remove("max_completion_tokens");
    object.insert(parameter_name.to_owned(), Value::from(limit));
}

fn map_transport_error(error: reqwest::Error) -> ApiError {
    if error.is_timeout() {
        ApiError::provider_timeout()
    } else {
        ApiError::upstream_error()
    }
}

#[cfg(test)]
mod tests {
    use axum::{http::StatusCode, response::IntoResponse};

    use crate::config::{Config, RuntimeConfig};

    use super::{ProviderRouter, SelectedProvider, apply_completion_token_limit};
    use crate::providers::capabilities::{
        CompletionTokenMapping, GEMINI_CAPABILITIES, OPENAI_CAPABILITIES,
    };

    fn configured_router() -> ProviderRouter {
        ProviderRouter::new(Config {
            runtime: RuntimeConfig::default(),
            gateway_api_key: None,
            openai_api_key: Some("openai-test-key".to_owned()),
            openai_model: "gpt-test".to_owned(),
            gemini_api_key: Some("gemini-test-key".to_owned()),
            gemini_model: Some("gemini-test".to_owned()),
            anthropic_api_key: Some("anthropic-test-key".to_owned()),
            anthropic_model: Some("claude-test".to_owned()),
            max_completion_tokens: 4096,
        })
        .expect("test HTTP client should initialize")
    }

    fn error_status(error: crate::errors::ApiError) -> StatusCode {
        error.into_response().status()
    }

    fn selected_provider<'a>(
        result: Result<SelectedProvider<'a>, crate::errors::ApiError>,
    ) -> SelectedProvider<'a> {
        match result {
            Ok(provider) => provider,
            Err(error) => panic!("expected provider route, got {}", error_status(error)),
        }
    }

    #[test]
    fn unprefixed_model_alias_selects_the_configured_openai_model() {
        let router = configured_router();
        let SelectedProvider::Compatible(provider) =
            selected_provider(router.select_provider("friendly-alias"))
        else {
            panic!("unprefixed model should use the OpenAI-compatible route");
        };
        assert_eq!(provider.capabilities.name, "openai");
        assert_eq!(provider.model, "gpt-test");
    }

    #[test]
    fn provider_prefixes_require_the_exact_configured_model() {
        let router = configured_router();
        for (requested, expected_provider, expected_model) in [
            ("openai/gpt-test", "openai", "gpt-test"),
            ("gemini/gemini-test", "gemini", "gemini-test"),
        ] {
            let SelectedProvider::Compatible(provider) =
                selected_provider(router.select_provider(requested))
            else {
                panic!("compatible provider prefix should select a compatible route");
            };
            assert_eq!(provider.capabilities.name, expected_provider);
            assert_eq!(provider.model, expected_model);
        }

        let SelectedProvider::Anthropic(provider) =
            selected_provider(router.select_provider("anthropic/claude-test"))
        else {
            panic!("Anthropic prefix should select native Messages route");
        };
        assert_eq!(provider.model_name(), "claude-test");

        assert_eq!(
            error_status(
                router
                    .select_provider("gemini/other-model")
                    .err()
                    .expect("incorrect provider model should fail")
            ),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            error_status(
                router
                    .select_provider("unknown/model")
                    .err()
                    .expect("unknown provider should fail")
            ),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn unavailable_provider_prefix_returns_service_unavailable() {
        let router = ProviderRouter::new(Config {
            runtime: RuntimeConfig::default(),
            gateway_api_key: None,
            openai_api_key: None,
            openai_model: "gpt-test".to_owned(),
            gemini_api_key: None,
            gemini_model: None,
            anthropic_api_key: None,
            anthropic_model: None,
            max_completion_tokens: 4096,
        })
        .expect("test HTTP client should initialize");

        assert_eq!(
            error_status(
                router
                    .select_provider("gemini/gemini-test")
                    .err()
                    .expect("unconfigured provider should fail")
            ),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn compatible_payload_uses_provider_completion_token_mapping() {
        let mut openai_legacy_payload = serde_json::json!({
            "max_tokens": 32,
            "messages": []
        });
        apply_completion_token_limit(
            openai_legacy_payload
                .as_object_mut()
                .expect("payload should be an object"),
            OPENAI_CAPABILITIES.completion_token_mapping,
            64,
        );
        assert_eq!(openai_legacy_payload["max_tokens"], 64);
        assert!(openai_legacy_payload.get("max_completion_tokens").is_none());

        let mut openai_modern_payload = serde_json::json!({
            "max_completion_tokens": 48,
            "messages": []
        });
        apply_completion_token_limit(
            openai_modern_payload
                .as_object_mut()
                .expect("payload should be an object"),
            OPENAI_CAPABILITIES.completion_token_mapping,
            64,
        );
        assert_eq!(openai_modern_payload["max_completion_tokens"], 64);
        assert!(openai_modern_payload.get("max_tokens").is_none());

        let mut openai_default_payload = serde_json::json!({"messages": []});
        apply_completion_token_limit(
            openai_default_payload
                .as_object_mut()
                .expect("payload should be an object"),
            OPENAI_CAPABILITIES.completion_token_mapping,
            128,
        );
        assert_eq!(openai_default_payload["max_completion_tokens"], 128);

        let mut gemini_payload = serde_json::json!({
            "max_completion_tokens": 48,
            "messages": []
        });
        apply_completion_token_limit(
            gemini_payload
                .as_object_mut()
                .expect("payload should be an object"),
            GEMINI_CAPABILITIES.completion_token_mapping,
            96,
        );
        assert_eq!(gemini_payload["max_tokens"], 96);
        assert!(gemini_payload.get("max_completion_tokens").is_none());
        assert_eq!(
            GEMINI_CAPABILITIES.completion_token_mapping,
            CompletionTokenMapping::MaxTokens
        );
    }
}
