use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use async_stream::try_stream;
use bytes::Bytes;
use futures_util::StreamExt;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};

use crate::{models::CompletionUsage, providers::ProviderStream};

static REQUEST_SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub fn new_request_id() -> String {
    let mut random_bytes = [0_u8; 16];
    if SystemRandom::new().fill(&mut random_bytes).is_ok() {
        let encoded = random_bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        return format!("rr-{encoded}");
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();
    let sequence = REQUEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("rr-{timestamp:x}-{sequence:x}")
}

pub fn normalize_completion_usage(response: &mut Value) -> Option<CompletionUsage> {
    let usage = response.get_mut("usage")?;
    let counts = completion_usage_from_value(usage)?;
    let usage_object = usage.as_object_mut()?;
    usage_object.insert(
        "prompt_tokens".to_owned(),
        Value::from(counts.prompt_tokens),
    );
    usage_object.insert(
        "completion_tokens".to_owned(),
        Value::from(counts.completion_tokens),
    );
    usage_object.insert("total_tokens".to_owned(), Value::from(counts.total_tokens));
    Some(counts)
}

pub fn log_completion_usage(
    request_id: &str,
    provider: &str,
    model: &str,
    usage: Option<CompletionUsage>,
    stream_completed: bool,
) {
    let counts = usage.unwrap_or(CompletionUsage {
        prompt_tokens: 0,
        completion_tokens: 0,
        total_tokens: 0,
    });
    tracing::info!(
        request_id,
        provider,
        model,
        usage_available = usage.is_some(),
        stream_completed,
        prompt_tokens = counts.prompt_tokens,
        completion_tokens = counts.completion_tokens,
        total_tokens = counts.total_tokens,
        "LLM completion usage"
    );
}

pub fn meter_stream(
    stream: ProviderStream,
    request_id: String,
    provider: &'static str,
    model: String,
    expose_usage: bool,
    max_sse_frame_bytes: usize,
) -> ProviderStream {
    let metered = try_stream! {
        let mut upstream = stream;
        let mut pending = Vec::new();
        let mut usage = None;
        let mut logged = false;
        let mut usage_emitted = false;
        let mut completion_id = "chatcmpl-unknown".to_owned();
        let mut response_model = model.clone();
        let mut created = 0_u64;

        while let Some(item) = upstream.next().await {
            let chunk = match item {
                Ok(chunk) => chunk,
                Err(error) => {
                    log_completion_usage(&request_id, provider, &model, usage, false);
                    Err(error)?
                }
            };
            pending.extend_from_slice(&chunk);

            while let Some(frame_length) = find_sse_frame(&pending) {
                if frame_length > max_sse_frame_bytes {
                    log_completion_usage(&request_id, provider, &model, usage, false);
                    Err(oversized_sse_frame_error())?;
                }
                let frame = pending.drain(..frame_length).collect::<Vec<_>>();
                let metadata = inspect_sse_frame(&frame);
                if let Some(id) = metadata.id.as_ref() {
                    completion_id.clone_from(id);
                }
                if let Some(stream_model) = metadata.model.as_ref() {
                    response_model.clone_from(stream_model);
                }
                if let Some(timestamp) = metadata.created {
                    created = timestamp;
                }
                if let Some(frame_usage) = metadata.usage {
                    usage = Some(frame_usage);
                }
                if metadata.done && !logged {
                    log_completion_usage(&request_id, provider, &model, usage, true);
                    logged = true;
                }

                if metadata.done {
                    if expose_usage
                        && !usage_emitted
                        && let Some(counts) = usage
                    {
                        yield encode_usage_chunk(&completion_id, &response_model, created, counts)?;
                        usage_emitted = true;
                    }
                    yield Bytes::from(frame);
                } else if !metadata.usage_only {
                    let should_strip_usage = metadata.has_usage
                        && (!expose_usage || metadata.usage_object);
                    if should_strip_usage {
                        yield Bytes::from(strip_usage_field(&frame).unwrap_or(frame));
                    } else {
                        yield Bytes::from(frame);
                    }
                }
            }

            if pending.len() > max_sse_frame_bytes {
                log_completion_usage(&request_id, provider, &model, usage, false);
                Err(oversized_sse_frame_error())?;
            }
        }

        if !pending.is_empty() {
            if !logged {
                log_completion_usage(&request_id, provider, &model, usage, false);
                logged = true;
            }
            Err(unterminated_sse_frame_error())?;
        }

        if !logged {
            log_completion_usage(&request_id, provider, &model, usage, false);
        }
        if expose_usage && !usage_emitted && let Some(counts) = usage {
            yield encode_usage_chunk(&completion_id, &response_model, created, counts)?;
        }
    };
    Box::pin(metered)
}

fn oversized_sse_frame_error() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "upstream SSE frame exceeds the configured limit",
    )
}

fn unterminated_sse_frame_error() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "upstream SSE stream ended before an event frame terminator",
    )
}

fn completion_usage_from_value(value: &Value) -> Option<CompletionUsage> {
    let prompt_tokens = value
        .get("prompt_tokens")
        .or_else(|| value.get("input_tokens"))
        .and_then(Value::as_u64)?;
    let completion_tokens = value
        .get("completion_tokens")
        .or_else(|| value.get("output_tokens"))
        .and_then(Value::as_u64)?;
    let total_tokens = value
        .get("total_tokens")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| prompt_tokens.saturating_add(completion_tokens));

    Some(CompletionUsage {
        prompt_tokens,
        completion_tokens,
        total_tokens,
    })
}

struct SseFrameMetadata {
    usage: Option<CompletionUsage>,
    usage_only: bool,
    has_usage: bool,
    usage_object: bool,
    done: bool,
    id: Option<String>,
    model: Option<String>,
    created: Option<u64>,
}

fn inspect_sse_frame(frame: &[u8]) -> SseFrameMetadata {
    let mut data_lines = Vec::new();
    if let Ok(frame_text) = std::str::from_utf8(frame) {
        for line in frame_text.lines() {
            if let Some(data) = line.strip_prefix("data:") {
                data_lines.push(data.trim_start());
            }
        }
    }
    let data = data_lines.join("\n");
    if data.trim() == "[DONE]" {
        return SseFrameMetadata {
            usage: None,
            usage_only: false,
            has_usage: false,
            usage_object: false,
            done: true,
            id: None,
            model: None,
            created: None,
        };
    }

    let parsed = serde_json::from_str::<Value>(&data).ok();
    let usage = parsed
        .as_ref()
        .and_then(|value| value.get("usage"))
        .and_then(completion_usage_from_value);
    let has_usage = parsed
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|object| object.contains_key("usage"));
    let usage_object = parsed
        .as_ref()
        .and_then(|value| value.get("usage"))
        .is_some_and(Value::is_object);
    let usage_only = parsed.as_ref().is_some_and(|value| {
        usage_object
            && value
                .get("choices")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty)
    });

    SseFrameMetadata {
        usage,
        usage_only,
        has_usage,
        usage_object,
        done: false,
        id: parsed
            .as_ref()
            .and_then(|value| value.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        model: parsed
            .as_ref()
            .and_then(|value| value.get("model"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        created: parsed
            .as_ref()
            .and_then(|value| value.get("created"))
            .and_then(Value::as_u64),
    }
}

fn encode_usage_chunk(
    completion_id: &str,
    model: &str,
    created: u64,
    usage: CompletionUsage,
) -> Result<Bytes, std::io::Error> {
    let chunk = json!({
        "id": completion_id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [],
        "usage": usage
    });
    let serialized = serde_json::to_string(&chunk).map_err(std::io::Error::other)?;
    Ok(Bytes::from(format!("data: {serialized}\n\n")))
}

fn strip_usage_field(frame: &[u8]) -> Option<Vec<u8>> {
    let frame_text = std::str::from_utf8(frame).ok()?;
    let data = frame_text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim_start)
        .collect::<Vec<_>>()
        .join("\n");
    let mut value = serde_json::from_str::<Value>(&data).ok()?;
    let object = value.as_object_mut()?;
    object.remove("usage")?;
    let serialized = serde_json::to_string(&value).ok()?;
    let mut output = Vec::new();
    for line in frame_text.lines() {
        if !line.starts_with("data:") {
            output.extend_from_slice(line.as_bytes());
            output.push(b'\n');
        }
    }
    output.extend_from_slice(format!("data: {serialized}\n\n").as_bytes());
    Some(output)
}

fn find_sse_frame(buffer: &[u8]) -> Option<usize> {
    for index in 0..buffer.len() {
        if buffer[index..].starts_with(b"\n\n") {
            return Some(index + 2);
        }
        if buffer[index..].starts_with(b"\r\n\r\n") {
            return Some(index + 4);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::io;

    use bytes::Bytes;
    use futures_util::{StreamExt, stream};
    use serde_json::{Value, json};

    use crate::limits::DEFAULT_SSE_FRAME_LIMIT_BYTES;
    use crate::providers::ProviderStream;

    use super::{meter_stream, normalize_completion_usage};

    fn source_stream(input: &str) -> ProviderStream {
        source_stream_with_chunk_size(input, 7)
    }

    fn source_stream_with_chunk_size(input: &str, chunk_size: usize) -> ProviderStream {
        let chunks = input
            .as_bytes()
            .chunks(chunk_size)
            .map(Bytes::copy_from_slice)
            .map(Ok::<_, io::Error>)
            .collect::<Vec<_>>();
        Box::pin(stream::iter(chunks))
    }

    async fn collect_text(mut stream: ProviderStream) -> String {
        let mut output = Vec::new();
        while let Some(chunk) = stream.next().await {
            output.extend_from_slice(&chunk.expect("test stream should not fail"));
        }
        String::from_utf8(output).expect("SSE output should be UTF-8")
    }

    async fn collect_result(mut stream: ProviderStream) -> (Vec<u8>, Option<io::ErrorKind>) {
        let mut output = Vec::new();
        let mut error = None;
        while let Some(item) = stream.next().await {
            match item {
                Ok(chunk) => output.extend_from_slice(&chunk),
                Err(stream_error) => {
                    error = Some(stream_error.kind());
                    break;
                }
            }
        }
        (output, error)
    }

    #[test]
    fn normalizes_provider_usage_aliases_and_preserves_extra_fields() {
        let mut response = json!({
            "usage": {
                "input_tokens": 11,
                "output_tokens": 7,
                "total_tokens": 18,
                "vendor_detail": "preserved"
            }
        });
        let usage = normalize_completion_usage(&mut response).unwrap();
        assert_eq!(usage.prompt_tokens, 11);
        assert_eq!(usage.completion_tokens, 7);
        assert_eq!(usage.total_tokens, 18);
        assert_eq!(response["usage"]["prompt_tokens"], 11);
        assert_eq!(response["usage"]["completion_tokens"], 7);
        assert_eq!(response["usage"]["vendor_detail"], "preserved");
    }

    #[tokio::test]
    async fn split_sse_frames_produce_one_normalized_final_usage_chunk() {
        let input = concat!(
            "data: {\"id\":\"chatcmpl-test\",\"created\":123,\"model\":\"gpt-test\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}],\"usage\":null}\n\n",
            "data: {\"id\":\"chatcmpl-test\",\"created\":123,\"model\":\"gpt-test\",\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":4,\"total_tokens\":13}}\n\n",
            "data: [DONE]\n\n"
        );
        let output = collect_text(meter_stream(
            source_stream(input),
            "req-test".to_owned(),
            "openai",
            "gpt-test".to_owned(),
            true,
            DEFAULT_SSE_FRAME_LIMIT_BYTES,
        ))
        .await;

        assert!(output.contains("hello"));
        assert!(output.contains("data: [DONE]"));
        let usage_chunks = output
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|data| serde_json::from_str::<Value>(data).ok())
            .filter(|chunk| chunk.get("usage").is_some_and(Value::is_object))
            .collect::<Vec<_>>();
        assert_eq!(usage_chunks.len(), 1);
        assert_eq!(usage_chunks[0]["choices"], json!([]));
        assert_eq!(usage_chunks[0]["usage"]["total_tokens"], 13);
    }

    #[tokio::test]
    async fn usage_fields_are_removed_when_client_did_not_request_them() {
        let input = concat!(
            "data: {\"id\":\"chatcmpl-test\",\"model\":\"gpt-test\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}],\"usage\":null}\n\n",
            "data: {\"id\":\"chatcmpl-test\",\"model\":\"gpt-test\",\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":4,\"total_tokens\":13}}\n\n",
            "data: [DONE]\n\n"
        );
        let output = collect_text(meter_stream(
            source_stream(input),
            "req-test".to_owned(),
            "gemini",
            "gemini-test".to_owned(),
            false,
            DEFAULT_SSE_FRAME_LIMIT_BYTES,
        ))
        .await;

        assert!(output.contains("hello"));
        assert!(output.contains("data: [DONE]"));
        assert!(!output.contains("usage"));
    }

    #[tokio::test]
    async fn usage_on_intermediate_provider_chunks_is_emitted_only_at_the_end() {
        let input = concat!(
            "data: {\"id\":\"chatcmpl-test\",\"model\":\"gemini-test\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"one\"},\"finish_reason\":null}],\"usage\":{\"prompt_tokens\":8,\"completion_tokens\":1,\"total_tokens\":9}}\n\n",
            "data: {\"id\":\"chatcmpl-test\",\"model\":\"gemini-test\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"two\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":8,\"completion_tokens\":2,\"total_tokens\":10}}\n\n",
            "data: [DONE]\n\n"
        );
        let output = collect_text(meter_stream(
            source_stream(input),
            "req-test".to_owned(),
            "gemini",
            "gemini-test".to_owned(),
            true,
            DEFAULT_SSE_FRAME_LIMIT_BYTES,
        ))
        .await;
        let usage_chunks = output
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|data| serde_json::from_str::<Value>(data).ok())
            .filter(|chunk| chunk.get("usage").is_some_and(Value::is_object))
            .collect::<Vec<_>>();

        assert_eq!(usage_chunks.len(), 1);
        assert_eq!(usage_chunks[0]["usage"]["completion_tokens"], 2);
    }

    #[tokio::test]
    async fn oversized_complete_sse_frame_errors_without_forwarding_partial_frame() {
        let content = "x".repeat(DEFAULT_SSE_FRAME_LIMIT_BYTES);
        let data = json!({
            "id": "chatcmpl-large",
            "model": "gpt-test",
            "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": null}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        });
        let input = format!("data: {}\n\n", data);
        assert!(input.len() > DEFAULT_SSE_FRAME_LIMIT_BYTES);

        let (output, error) = collect_result(meter_stream(
            source_stream_with_chunk_size(&input, input.len()),
            "req-test".to_owned(),
            "openai",
            "gpt-test".to_owned(),
            true,
            DEFAULT_SSE_FRAME_LIMIT_BYTES,
        ))
        .await;

        assert!(output.is_empty());
        assert_eq!(error, Some(io::ErrorKind::InvalidData));
    }

    #[tokio::test]
    async fn oversized_unterminated_sse_frame_errors_without_raw_passthrough() {
        let input = format!("data: {}", "x".repeat(DEFAULT_SSE_FRAME_LIMIT_BYTES + 1));

        let (output, error) = collect_result(meter_stream(
            source_stream_with_chunk_size(&input, 32 * 1024),
            "req-test".to_owned(),
            "openai",
            "gpt-test".to_owned(),
            false,
            DEFAULT_SSE_FRAME_LIMIT_BYTES,
        ))
        .await;

        assert!(output.is_empty());
        assert_eq!(error, Some(io::ErrorKind::InvalidData));
    }

    #[tokio::test]
    async fn short_unterminated_sse_frame_errors_without_forwarding_bytes() {
        let input = "data: {\"id\":\"chatcmpl-test\",\"model\":\"gpt-test\",\"choices\":[]}";
        assert!(input.len() < DEFAULT_SSE_FRAME_LIMIT_BYTES);

        let (output, error) = collect_result(meter_stream(
            source_stream(input),
            "req-test".to_owned(),
            "openai",
            "gpt-test".to_owned(),
            false,
            DEFAULT_SSE_FRAME_LIMIT_BYTES,
        ))
        .await;

        assert!(output.is_empty());
        assert_eq!(error, Some(io::ErrorKind::UnexpectedEof));
    }

    #[tokio::test]
    async fn crlf_terminated_sse_frame_is_forwarded() {
        let input =
            "data: {\"id\":\"chatcmpl-test\",\"model\":\"gpt-test\",\"choices\":[]}\r\n\r\n";

        let output = collect_text(meter_stream(
            source_stream(input),
            "req-test".to_owned(),
            "openai",
            "gpt-test".to_owned(),
            false,
            DEFAULT_SSE_FRAME_LIMIT_BYTES,
        ))
        .await;

        assert_eq!(output, input);
    }
}
