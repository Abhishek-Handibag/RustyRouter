use async_stream::try_stream;
use bytes::Bytes;
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::io;

use crate::{errors::ApiError, models::ChatCompletionRequest, providers::ProviderStream};

const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2026-10-21";
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct AnthropicProvider {
    client: Client,
    api_key: Option<String>,
    model: String,
    max_completion_tokens: u32,
}

impl AnthropicProvider {
    pub fn new(
        client: Client,
        api_key: Option<String>,
        model: String,
        max_completion_tokens: u32,
    ) -> Self {
        Self {
            client,
            api_key,
            model,
            max_completion_tokens,
        }
    }

    pub fn model_name(&self) -> &str {
        &self.model
    }

    pub fn is_configured(&self) -> bool {
        self.api_key.is_some()
    }

    pub async fn chat_completion(
        &self,
        request: &ChatCompletionRequest,
    ) -> Result<Value, ApiError> {
        let mut response = self.send(request, false).await?;
        if response
            .content_length()
            .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
        {
            return Err(ApiError::upstream_error());
        }

        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(map_transport_error)? {
            if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(ApiError::upstream_error());
            }
            body.extend_from_slice(&chunk);
        }
        let response: Value =
            serde_json::from_slice(&body).map_err(|_| ApiError::upstream_error())?;
        to_openai_completion(response, &self.model)
    }

    pub async fn chat_completion_stream(
        &self,
        request: &ChatCompletionRequest,
    ) -> Result<ProviderStream, ApiError> {
        let response = self.send(request, true).await?;
        let mut events = response.bytes_stream().eventsource();
        let model = self.model.clone();
        let stream = try_stream! {
            let mut completion_id = None;
            let mut prompt_tokens = 0_u64;
            let mut completion_tokens = 0_u64;
            while let Some(event) = events.next().await {
                let event = event.map_err(io::Error::other)?;
                let data: Value = serde_json::from_str(&event.data).map_err(io::Error::other)?;
                match event.event.as_str() {
                    "message_start" => {
                        let message = data.get("message").unwrap_or(&Value::Null);
                        prompt_tokens = message
                            .get("usage")
                            .and_then(anthropic_total_input_tokens)
                            .unwrap_or(0);
                        let provider_id = message.get("id").and_then(Value::as_str).unwrap_or("unknown");
                        let id = format!("chatcmpl-{provider_id}");
                        completion_id = Some(id.clone());
                        let chunk = json!({
                            "id": id,
                            "object": "chat.completion.chunk",
                            "created": 0,
                            "model": message.get("model").and_then(Value::as_str).unwrap_or(&model),
                            "choices": [{"index": 0, "delta": {"role": "assistant"}, "finish_reason": null}]
                        });
                        yield encode_sse(&chunk)?;
                    }
                    "content_block_delta" => {
                        if data.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") {
                            if let Some(text) = data.pointer("/delta/text").and_then(Value::as_str) {
                                let chunk = json!({
                                    "id": completion_id.as_deref().unwrap_or("chatcmpl-unknown"),
                                    "object": "chat.completion.chunk",
                                    "created": 0,
                                    "model": model,
                                    "choices": [{"index": 0, "delta": {"content": text}, "finish_reason": null}]
                                });
                                yield encode_sse(&chunk)?;
                            }
                        }
                    }
                    "message_delta" => {
                        completion_tokens = data
                            .pointer("/usage/output_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(completion_tokens);
                        let finish_reason = map_stop_reason(data.pointer("/delta/stop_reason").and_then(Value::as_str));
                        let chunk = json!({
                            "id": completion_id.as_deref().unwrap_or("chatcmpl-unknown"),
                            "object": "chat.completion.chunk",
                            "created": 0,
                            "model": model,
                            "choices": [{"index": 0, "delta": {}, "finish_reason": finish_reason}]
                        });
                        yield encode_sse(&chunk)?;
                        let usage_chunk = json!({
                            "id": completion_id.as_deref().unwrap_or("chatcmpl-unknown"),
                            "object": "chat.completion.chunk",
                            "created": 0,
                            "model": model,
                            "choices": [],
                            "usage": {
                                "prompt_tokens": prompt_tokens,
                                "completion_tokens": completion_tokens,
                                "total_tokens": prompt_tokens.saturating_add(completion_tokens)
                            }
                        });
                        yield encode_sse(&usage_chunk)?;
                    }
                    "error" => Err(io::Error::other("Anthropic stream returned an error"))?,
                    "message_stop" => yield Bytes::from_static(b"data: [DONE]\n\n"),
                    "ping" | "content_block_start" | "content_block_stop" => {}
                    _ => {}
                }
            }
        };
        Ok(Box::pin(stream))
    }

    async fn send(
        &self,
        request: &ChatCompletionRequest,
        streaming: bool,
    ) -> Result<reqwest::Response, ApiError> {
        let api_key = self
            .api_key
            .as_deref()
            .ok_or_else(ApiError::provider_not_configured)?;
        let payload = self.to_anthropic_request(request, streaming)?;
        let response = self
            .client
            .post(MESSAGES_URL)
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .json(&payload)
            .send()
            .await
            .map_err(map_transport_error)?;

        let status = response.status();
        if !status.is_success() {
            tracing::warn!(upstream_provider = "anthropic", upstream_status = %status, "Provider chat completion request failed");
            return Err(
                if status == StatusCode::TOO_MANY_REQUESTS || status.as_u16() == 529 {
                    ApiError::provider_rate_limited()
                } else {
                    ApiError::upstream_error()
                },
            );
        }
        Ok(response)
    }

    fn to_anthropic_request(
        &self,
        request: &ChatCompletionRequest,
        streaming: bool,
    ) -> Result<Value, ApiError> {
        let max_tokens = request.completion_token_limit(self.max_completion_tokens)?;
        let unsupported = request.options.keys().find(|key| {
            !matches!(
                key.as_str(),
                "max_tokens"
                    | "stop"
                    | "temperature"
                    | "top_p"
                    | "metadata"
                    | "thinking"
                    | "output_config"
            )
        });
        if let Some(field) = unsupported {
            return Err(ApiError::invalid_request(format!(
                "request option '{field}' is not supported by the native Anthropic adapter"
            )));
        }

        let mut system_parts = Vec::new();
        let mut messages = Vec::new();
        let mut conversation_started = false;
        for message in &request.messages {
            match message.role {
                crate::models::Role::System | crate::models::Role::Developer => {
                    if conversation_started {
                        return Err(ApiError::invalid_request(
                            "system and developer messages must appear before conversation messages for Anthropic",
                        ));
                    }
                    system_parts.push(message.content.as_str());
                }
                crate::models::Role::User => {
                    conversation_started = true;
                    messages.push(json!({"role": "user", "content": message.content}));
                }
                crate::models::Role::Assistant => {
                    conversation_started = true;
                    messages.push(json!({"role": "assistant", "content": message.content}));
                }
                crate::models::Role::Tool => {
                    return Err(ApiError::invalid_request(
                        "tool messages are not supported by the native Anthropic adapter yet",
                    ));
                }
            }
        }
        if messages.is_empty() {
            return Err(ApiError::invalid_request(
                "Anthropic requests require at least one user or assistant message",
            ));
        }

        let mut payload = json!({
            "model": self.model,
            "max_tokens": max_tokens,
            "messages": messages,
            "stream": streaming
        });
        let object = payload
            .as_object_mut()
            .ok_or_else(ApiError::upstream_error)?;
        if !system_parts.is_empty() {
            object.insert("system".to_owned(), Value::String(system_parts.join("\n")));
        }
        if let Some(stop) = request.options.get("stop") {
            let sequences = match stop {
                Value::String(sequence) => vec![sequence.clone()],
                Value::Array(items) => items
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| ApiError::invalid_request("stop values must be strings"))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                _ => {
                    return Err(ApiError::invalid_request(
                        "stop must be a string or string array",
                    ));
                }
            };
            object.insert("stop_sequences".to_owned(), json!(sequences));
        }
        for field in ["top_k", "metadata", "thinking", "output_config"] {
            if let Some(value) = request.options.get(field) {
                object.insert(field.to_owned(), value.clone());
            }
        }
        for (field, default) in [("temperature", 1.0), ("top_p", 0.99)] {
            if let Some(value) = request.options.get(field) {
                if value.as_f64() != Some(default) {
                    return Err(ApiError::invalid_request(format!(
                        "{field} must be omitted or set to its Anthropic default for this adapter"
                    )));
                }
            }
        }
        Ok(payload)
    }
}

fn to_openai_completion(response: Value, configured_model: &str) -> Result<Value, ApiError> {
    let content = response
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(ApiError::upstream_error)?;
    let text = content
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<String>();
    let usage = response.get("usage").and_then(|usage| {
        let prompt_tokens = anthropic_total_input_tokens(usage)?;
        let completion_tokens = usage.get("output_tokens").and_then(Value::as_u64)?;
        Some(json!({
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens.saturating_add(completion_tokens)
        }))
    });

    let mut completion = json!({
        "id": response.get("id").and_then(Value::as_str).unwrap_or("chatcmpl-anthropic"),
        "object": "chat.completion",
        "created": 0,
        "model": response.get("model").and_then(Value::as_str).unwrap_or(configured_model),
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": text},
            "finish_reason": map_stop_reason(response.get("stop_reason").and_then(Value::as_str))
        }],
    });
    if let Some(usage) = usage {
        completion["usage"] = usage;
    }
    Ok(completion)
}

fn anthropic_total_input_tokens(usage: &Value) -> Option<u64> {
    let input_tokens = usage.get("input_tokens").and_then(Value::as_u64)?;
    let cache_creation_tokens = usage
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read_tokens = usage
        .get("cache_read_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    Some(
        input_tokens
            .saturating_add(cache_creation_tokens)
            .saturating_add(cache_read_tokens),
    )
}

fn map_stop_reason(reason: Option<&str>) -> &'static str {
    match reason {
        Some("max_tokens") => "length",
        Some("tool_use") => "tool_calls",
        Some("refusal") => "content_filter",
        Some("end_turn" | "stop_sequence") => "stop",
        _ => "stop",
    }
}

fn encode_sse(data: &Value) -> Result<Bytes, io::Error> {
    let serialized = serde_json::to_string(data).map_err(io::Error::other)?;
    Ok(Bytes::from(format!("data: {serialized}\n\n")))
}

fn map_transport_error(error: reqwest::Error) -> ApiError {
    if error.is_timeout() {
        ApiError::provider_timeout()
    } else {
        ApiError::upstream_error()
    }
}
