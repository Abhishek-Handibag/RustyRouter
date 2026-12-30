use async_stream::try_stream;
use bytes::Bytes;
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    errors::ApiError,
    limits::{declared_size_exceeds, would_exceed_limit},
    models::ChatCompletionRequest,
    providers::{
        ProviderStream,
        capabilities::{ANTHROPIC_CAPABILITIES, RequestOptionBehavior, ToolCallSupport},
    },
};

const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2026-10-21";

#[derive(Clone)]
pub struct AnthropicProvider {
    client: Client,
    api_key: Option<String>,
    model: String,
    max_completion_tokens: u32,
    max_response_bytes: usize,
}

impl AnthropicProvider {
    pub fn new(
        client: Client,
        api_key: Option<String>,
        model: String,
        max_completion_tokens: u32,
        max_response_bytes: usize,
    ) -> Self {
        Self {
            client,
            api_key,
            model,
            max_completion_tokens,
            max_response_bytes,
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
        if declared_size_exceeds(response.content_length(), self.max_response_bytes) {
            return Err(ApiError::upstream_error());
        }

        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(map_transport_error)? {
            if would_exceed_limit(body.len(), chunk.len(), self.max_response_bytes) {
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
        let mut translator = AnthropicStreamTranslator::new(self.model.clone());
        let stream = try_stream! {
            while let Some(event) = events.next().await {
                let event = event.map_err(io::Error::other)?;
                let data: Value = serde_json::from_str(&event.data).map_err(io::Error::other)?;
                for chunk in translator.handle(&event.event, data)? {
                    yield chunk;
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
        if streaming && !ANTHROPIC_CAPABILITIES.supports_streaming {
            return Err(ApiError::invalid_request(
                "streaming is not supported by the native Anthropic adapter",
            ));
        }
        let max_tokens = request.completion_token_limit(self.max_completion_tokens)?;
        let unsupported = request
            .options
            .keys()
            .find(|key| !ANTHROPIC_CAPABILITIES.allows_request_option(key));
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
                    if ANTHROPIC_CAPABILITIES.tool_calls == ToolCallSupport::Unsupported {
                        return Err(ApiError::invalid_request(
                            "tool messages are not supported by the native Anthropic adapter yet",
                        ));
                    }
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
        for option in ANTHROPIC_CAPABILITIES.request_options {
            if option.behavior == RequestOptionBehavior::Forward {
                if let Some(value) = request.options.get(option.name) {
                    object.insert(option.name.to_owned(), value.clone());
                }
            }
        }
        for option in ANTHROPIC_CAPABILITIES.request_options {
            if let Some(RequestOptionBehavior::DefaultOnly(default)) =
                ANTHROPIC_CAPABILITIES.request_option(option.name)
                && let Some(value) = request.options.get(option.name)
            {
                if value.as_f64() != Some(default) {
                    return Err(ApiError::invalid_request(format!(
                        "{} must be omitted or set to its Anthropic default for this adapter",
                        option.name
                    )));
                }
            }
        }
        Ok(payload)
    }
}

struct AnthropicStreamTranslator {
    model: String,
    completion_id: Option<String>,
    created: u64,
    prompt_tokens: u64,
    completion_tokens: u64,
}

impl AnthropicStreamTranslator {
    fn new(model: String) -> Self {
        Self {
            model,
            completion_id: None,
            created: unix_timestamp(),
            prompt_tokens: 0,
            completion_tokens: 0,
        }
    }

    fn handle(&mut self, event_name: &str, data: Value) -> Result<Vec<Bytes>, io::Error> {
        let completion_id = self.completion_id.as_deref().unwrap_or("chatcmpl-unknown");
        match event_name {
            "message_start" => {
                let message = data.get("message").unwrap_or(&Value::Null);
                self.prompt_tokens = message
                    .get("usage")
                    .and_then(anthropic_total_input_tokens)
                    .unwrap_or(0);
                let id = normalize_completion_id(message.get("id").and_then(Value::as_str));
                self.completion_id = Some(id.clone());
                let chunk = json!({
                    "id": id,
                    "object": "chat.completion.chunk",
                    "created": self.created,
                    "model": message.get("model").and_then(Value::as_str).unwrap_or(&self.model),
                    "choices": [{"index": 0, "delta": {"role": "assistant"}, "finish_reason": null}]
                });
                Ok(vec![encode_sse(&chunk)?])
            }
            "content_block_delta" => {
                if data.pointer("/delta/type").and_then(Value::as_str) != Some("text_delta") {
                    return Ok(Vec::new());
                }
                let Some(text) = data.pointer("/delta/text").and_then(Value::as_str) else {
                    return Ok(Vec::new());
                };
                let chunk = json!({
                    "id": completion_id,
                    "object": "chat.completion.chunk",
                    "created": self.created,
                    "model": self.model,
                    "choices": [{"index": 0, "delta": {"content": text}, "finish_reason": null}]
                });
                Ok(vec![encode_sse(&chunk)?])
            }
            "message_delta" => {
                self.completion_tokens = data
                    .pointer("/usage/output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(self.completion_tokens);
                let finish_reason =
                    map_stop_reason(data.pointer("/delta/stop_reason").and_then(Value::as_str));
                let finish_chunk = json!({
                    "id": completion_id,
                    "object": "chat.completion.chunk",
                    "created": self.created,
                    "model": self.model,
                    "choices": [{"index": 0, "delta": {}, "finish_reason": finish_reason}]
                });
                let usage_chunk = json!({
                    "id": completion_id,
                    "object": "chat.completion.chunk",
                    "created": self.created,
                    "model": self.model,
                    "choices": [],
                    "usage": {
                        "prompt_tokens": self.prompt_tokens,
                        "completion_tokens": self.completion_tokens,
                        "total_tokens": self.prompt_tokens.saturating_add(self.completion_tokens)
                    }
                });
                Ok(vec![encode_sse(&finish_chunk)?, encode_sse(&usage_chunk)?])
            }
            "error" => Err(io::Error::other("Anthropic stream returned an error")),
            "message_stop" => Ok(vec![Bytes::from_static(b"data: [DONE]\n\n")]),
            "ping" | "content_block_start" | "content_block_stop" => Ok(Vec::new()),
            _ => Ok(Vec::new()),
        }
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
        "id": normalize_completion_id(response.get("id").and_then(Value::as_str)),
        "object": "chat.completion",
        "created": unix_timestamp(),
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

fn normalize_completion_id(provider_id: Option<&str>) -> String {
    let provider_id = provider_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or("anthropic");
    match provider_id.strip_prefix("chatcmpl-") {
        Some(_) => provider_id.to_owned(),
        None => format!("chatcmpl-{provider_id}"),
    }
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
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

#[cfg(test)]
mod tests {
    use axum::{http::StatusCode, response::IntoResponse};
    use reqwest::Client;
    use serde_json::{Value, from_value, json};

    use crate::models::ChatCompletionRequest;

    use super::{
        AnthropicProvider, AnthropicStreamTranslator, normalize_completion_id, to_openai_completion,
    };

    fn provider() -> AnthropicProvider {
        AnthropicProvider::new(
            Client::new(),
            Some("test-key".to_owned()),
            "claude-test".to_owned(),
            4096,
            16 * 1024 * 1024,
        )
    }

    fn request(value: Value) -> ChatCompletionRequest {
        from_value(value).expect("fixture should match chat request schema")
    }

    fn event_data(bytes: &[u8]) -> Value {
        let frame = std::str::from_utf8(bytes).expect("SSE should be UTF-8");
        let data = frame
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .expect("SSE frame should contain data");
        serde_json::from_str(data).expect("SSE data should be JSON")
    }

    fn error_status(error: crate::errors::ApiError) -> StatusCode {
        error.into_response().status()
    }

    fn successful_json(result: Result<Value, crate::errors::ApiError>) -> Value {
        match result {
            Ok(value) => value,
            Err(error) => panic!(
                "expected valid provider translation, got {}",
                error_status(error)
            ),
        }
    }

    #[test]
    fn request_translation_hoists_leading_system_messages_and_maps_limits() {
        let request = request(json!({
            "model": "anthropic/claude-test",
            "messages": [
                {"role": "system", "content": "system guidance"},
                {"role": "developer", "content": "developer guidance"},
                {"role": "user", "content": "hello"},
                {"role": "assistant", "content": "hi"}
            ],
            "max_tokens": 64,
            "top_k": 12,
            "stop": ["END", "STOP"],
            "stream": true
        }));
        let payload =
            successful_json(provider().to_anthropic_request(&request, request.stream_requested()));

        assert_eq!(payload["model"], "claude-test");
        assert_eq!(payload["max_tokens"], 64);
        assert_eq!(payload["system"], "system guidance\ndeveloper guidance");
        assert_eq!(payload["stream"], true);
        assert_eq!(payload["stop_sequences"], json!(["END", "STOP"]));
        assert_eq!(payload["top_k"], 12);
        assert_eq!(payload["messages"][0]["role"], "user");
        assert_eq!(payload["messages"][1]["role"], "assistant");
    }

    #[test]
    fn unsupported_options_and_tool_messages_return_bad_request() {
        let unsupported = request(json!({
            "model": "anthropic/claude-test",
            "messages": [{"role": "user", "content": "hello"}],
            "presence_penalty": 0.5
        }));
        assert_eq!(
            error_status(
                provider()
                    .to_anthropic_request(&unsupported, false)
                    .unwrap_err()
            ),
            StatusCode::BAD_REQUEST
        );

        let non_default_sampling = request(json!({
            "model": "anthropic/claude-test",
            "messages": [{"role": "user", "content": "hello"}],
            "temperature": 0.5
        }));
        assert_eq!(
            error_status(
                provider()
                    .to_anthropic_request(&non_default_sampling, false)
                    .unwrap_err()
            ),
            StatusCode::BAD_REQUEST
        );

        let tool_message = request(json!({
            "model": "anthropic/claude-test",
            "messages": [{"role": "tool", "content": "tool result"}]
        }));
        assert_eq!(
            error_status(
                provider()
                    .to_anthropic_request(&tool_message, false)
                    .unwrap_err()
            ),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn response_translation_counts_cached_input_and_maps_finish_reason() {
        let response = successful_json(to_openai_completion(
            json!({
                "id": "msg_test",
                "model": "claude-test",
                "content": [
                    {"type": "thinking", "thinking": "hidden"},
                    {"type": "text", "text": "hello"}
                ],
                "stop_reason": "max_tokens",
                "usage": {
                    "input_tokens": 10,
                    "cache_creation_input_tokens": 5,
                    "cache_read_input_tokens": 15,
                    "output_tokens": 7
                }
            }),
            "claude-configured",
        ));

        assert_eq!(response["choices"][0]["message"]["content"], "hello");
        assert_eq!(response["id"], "chatcmpl-msg_test");
        assert!(
            response["created"]
                .as_u64()
                .is_some_and(|created| created > 0)
        );
        assert_eq!(response["choices"][0]["finish_reason"], "length");
        assert_eq!(response["usage"]["prompt_tokens"], 30);
        assert_eq!(response["usage"]["completion_tokens"], 7);
        assert_eq!(response["usage"]["total_tokens"], 37);
    }

    #[test]
    fn response_without_provider_usage_does_not_fabricate_zero_counts() {
        let response = successful_json(to_openai_completion(
            json!({"content": [{"type": "text", "text": "hello"}]}),
            "claude-configured",
        ));
        assert!(response.get("usage").is_none());
    }

    #[test]
    fn completion_ids_are_prefixed_once_and_have_a_consistent_fallback() {
        assert_eq!(
            normalize_completion_id(Some("msg_test")),
            "chatcmpl-msg_test"
        );
        assert_eq!(
            normalize_completion_id(Some("chatcmpl-msg_test")),
            "chatcmpl-msg_test"
        );
        assert_eq!(normalize_completion_id(None), "chatcmpl-anthropic");
    }

    #[test]
    fn streaming_events_become_chat_chunks_and_one_usage_chunk() {
        let mut translator = AnthropicStreamTranslator::new("claude-test".to_owned());

        let start = translator
            .handle(
                "message_start",
                json!({
                    "message": {
                        "id": "msg_test",
                        "model": "claude-test",
                        "usage": {
                            "input_tokens": 10,
                            "cache_creation_input_tokens": 5,
                            "cache_read_input_tokens": 15
                        }
                    }
                }),
            )
            .unwrap();
        assert_eq!(
            event_data(&start[0])["choices"][0]["delta"]["role"],
            "assistant"
        );
        let completion_id = event_data(&start[0])["id"].clone();
        let created = event_data(&start[0])["created"].clone();
        assert_eq!(completion_id, "chatcmpl-msg_test");
        assert!(created.as_u64().is_some_and(|created| created > 0));

        let text = translator
            .handle(
                "content_block_delta",
                json!({"delta": {"type": "text_delta", "text": "hello"}}),
            )
            .unwrap();
        assert_eq!(
            event_data(&text[0])["choices"][0]["delta"]["content"],
            "hello"
        );
        assert_eq!(event_data(&text[0])["id"], completion_id);
        assert_eq!(event_data(&text[0])["created"], created);

        let finish = translator
            .handle(
                "message_delta",
                json!({"delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 7}}),
            )
            .unwrap();
        assert_eq!(finish.len(), 2);
        assert_eq!(
            event_data(&finish[0])["choices"][0]["finish_reason"],
            "stop"
        );
        assert_eq!(event_data(&finish[0])["id"], completion_id);
        assert_eq!(event_data(&finish[0])["created"], created);
        let usage = event_data(&finish[1]);
        assert_eq!(usage["id"], completion_id);
        assert_eq!(usage["created"], created);
        assert_eq!(usage["choices"], json!([]));
        assert_eq!(usage["usage"]["prompt_tokens"], 30);
        assert_eq!(usage["usage"]["completion_tokens"], 7);
        assert_eq!(usage["usage"]["total_tokens"], 37);

        let done = translator.handle("message_stop", Value::Null).unwrap();
        assert_eq!(done[0].as_ref(), b"data: [DONE]\n\n");
    }

    #[test]
    fn streaming_error_event_is_returned_as_an_error_without_provider_text() {
        let mut translator = AnthropicStreamTranslator::new("claude-test".to_owned());
        let error = translator
            .handle(
                "error",
                json!({"error": {"message": "provider detail must not be forwarded"}}),
            )
            .unwrap_err();
        assert_eq!(error.to_string(), "Anthropic stream returned an error");
    }
}
