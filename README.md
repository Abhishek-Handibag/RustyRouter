# RustyRouter

RustyRouter is an OpenAI-style LLM gateway built with Rust, Axum, and Tokio. It routes chat completions to configured OpenAI, Gemini, or Anthropic models, supports server-sent event streaming, and protects model and completion endpoints with a bearer token.

## Features

- `POST /v1/chat/completions` with JSON and streaming responses
- `GET /v1/models` lists configured upstream models
- `GET /v1/models/{model_id}` returns one configured model or `404`
- Bearer token authentication for gateway API routes
- Configurable completion-token default and maximum
- Swagger UI and generated OpenAPI document
- Configurable listener, graceful shutdown, upstream timeouts, and bounded body/frame limits
- Request validation, bounded request and buffered response sizes, and sanitized provider errors
- Normalized token usage, request IDs, and privacy-safe usage logs
- Automated tests for authentication, request validation, provider routing, translation, streaming, and size limits

## Quick start

Install Rust and Cargo, then copy `.env.example` to `.env` and set:

- `OPENAI_API_KEY` to your OpenAI API key
- `GATEWAY_API_KEY` to a unique, high-entropy token of at least 32 characters

Values beginning with `replace-with-` are treated as unconfigured for the gateway, OpenAI, Gemini, and Anthropic keys. Set a real provider key to enable that route; `.env` is ignored by Git, so keep real secrets there or in your deployment's secret manager.

Start the server:

```text
cargo run
```

It listens on `http://127.0.0.1:8080`.

## Configuration

| Variable | Default | Description |
| --- | --- | --- |
| HOST, PORT | 127.0.0.1, 8080 | Listener host and port. PORT must be from 1 through 65535; invalid listener settings stop startup. |
| UPSTREAM_CONNECT_TIMEOUT_SECONDS | 10 | Upstream connection timeout in seconds; valid range is 1 to 300 |
| UPSTREAM_REQUEST_TIMEOUT_SECONDS | 90 | Total upstream request timeout in seconds; valid range is 1 to 3600 |
| MAX_REQUEST_BODY_BYTES | 1048576 | Maximum client request body; valid range is 1 to 16777216 bytes |
| MAX_UPSTREAM_RESPONSE_BYTES | 16777216 | Maximum buffered upstream response; valid range is 1 to 67108864 bytes |
| MAX_SSE_FRAME_BYTES | 1048576 | Maximum individual SSE frame buffered for metering; valid range is 1 to 16777216 bytes |
| `OPENAI_API_KEY` | unset | OpenAI credential used for upstream requests; empty values and `replace-with-` placeholders are treated as unset |
| `GATEWAY_API_KEY` | unset | Required bearer token for `/v1/chat/completions` and `/v1/models`; must be at least 32 characters and cannot use the `replace-with-` placeholder prefix |
| `OPENAI_MODEL` | `gpt-6-luna` | Upstream model used for all client model aliases |
| `GEMINI_API_KEY`, `GEMINI_MODEL` | unset | Optional Gemini route, advertised as `gemini/<GEMINI_MODEL>` when both are configured; empty or `replace-with-` keys are treated as unset |
| `ANTHROPIC_API_KEY`, `ANTHROPIC_MODEL` | unset | Optional Anthropic route, advertised as `anthropic/<ANTHROPIC_MODEL>` when both are configured; empty or `replace-with-` keys are treated as unset |
| `MAX_COMPLETION_TOKENS` | `4096` | Default and maximum accepted completion token count; valid range is 1 to 128000 |
| `RUST_LOG` | `info` | Tracing log filter, such as `debug` |

If `MAX_COMPLETION_TOKENS` is invalid, the gateway logs a warning and uses `4096`. The gateway adds the configured maximum to requests that omit both `max_completion_tokens` and `max_tokens`. Requests above the configured maximum are rejected with `400`.

Gemini and Anthropic must each be configured with both a key and model; a partial pair stops startup with a configuration error. OpenAI remains optional so the gateway can run with another configured provider.

Invalid timeout, completion-token, and byte-limit settings log a warning and use their defaults. The startup log reports the effective bind address, provider configuration state, completion-token ceiling, timeouts, and size limits without logging credentials. On Unix, the server handles both Ctrl+C and SIGTERM with graceful shutdown; Ctrl+C is supported on other platforms. Set HOST to 0.0.0.0 when the service needs to accept connections from outside its local interface, such as in a container.

## API

`/health` is public. The model and chat endpoints require:

```text
Authorization: Bearer YOUR_GATEWAY_API_KEY
```

List configured models:

```text
curl http://127.0.0.1:8080/v1/models -H "Authorization: Bearer YOUR_GATEWAY_API_KEY"
```

Get one model returned by that list. URL-encode `/` in provider-prefixed IDs:

```text
curl http://127.0.0.1:8080/v1/models/gemini%2Fgemini-3-flash-preview -H "Authorization: Bearer YOUR_GATEWAY_API_KEY"
```

Create a completion:

```text
curl http://127.0.0.1:8080/v1/chat/completions -H "Authorization: Bearer YOUR_GATEWAY_API_KEY" -H "Content-Type: application/json" -d "{\"model\":\"default\",\"messages\":[{\"role\":\"user\",\"content\":\"Hello!\"}]}"
```

Malformed JSON and JSON that does not match the chat request schema return `400 Bad Request`. Request bodies above the configured limit return `413 Payload Too Large` (1 MiB by default).

The default OpenAI route accepts a client-facing model alias and sends requests to `OPENAI_MODEL`. To select another configured provider, use the exact prefixed model ID returned by `/v1/models`, such as `gemini/gemini-3-flash-preview` or `anthropic/claude-sonnet-4-6`. Gemini uses Google's OpenAI-compatible endpoint. Anthropic uses the native Messages API, with its request and text response translated to the gateway's Chat Completions format. Its SSE events are translated to OpenAI-style chunks. The adapter supports text conversations and selected Anthropic options (`stop`, `top_k`, `metadata`, `thinking`, and `output_config`); tool calls and unsupported OpenAI options return `400`. `temperature` and `top_p` are accepted only when omitted or set to the adapter's Anthropic defaults. Clients may use either `max_completion_tokens` or the legacy `max_tokens`; the gateway enforces its configured limit, preserves the chosen field for OpenAI, and sends Gemini's `max_tokens` field.

See Anthropic's [Messages API reference](https://platform.claude.com/docs/en/api/messages/create) and [streaming event documentation](https://platform.claude.com/docs/en/build-with-claude/streaming) for provider behavior and event details.

Anthropic response IDs use the `chatcmpl-` prefix, and `created` uses Unix time in seconds for both buffered and streamed responses.

Successful chat responses include an `x-request-id` header. Token usage is returned when the provider supplies it and is logged with the request ID, provider, and model; prompts, completions, and credentials are never included in usage logs. For streamed requests, set `stream_options.include_usage` to `true` to receive a final usage chunk. Usage records are not persisted and cost estimation is not implemented.

The gateway buffers each complete SSE frame for usage metering, up to 1 MiB per frame by default. Frames must end with an SSE blank line (`\n\n` or `\r\n\r\n`). Set MAX_SSE_FRAME_BYTES to change the limit. If a frame exceeds the limit or the upstream ends before its frame terminator, the stream ends with an error and the partial frame is not forwarded.

For streaming, set `stream` to `true` and use `curl -N` to disable client-side output buffering:

```text
curl -N http://127.0.0.1:8080/v1/chat/completions -H "Authorization: Bearer YOUR_GATEWAY_API_KEY" -H "Content-Type: application/json" -d "{\"model\":\"default\",\"stream\":true,\"messages\":[{\"role\":\"user\",\"content\":\"Hello!\"}]}"
```

## API documentation

Start the server, then open [Swagger UI](http://127.0.0.1:8080/swagger-ui). The OpenAPI document is available at [OpenAPI JSON](http://127.0.0.1:8080/api-doc/openapi.json). Use Swagger's **Authorize** button to enter the gateway bearer token.

## Development

```text
cargo fmt
cargo check
cargo test
cargo clippy --all-targets -- -D warnings
```

See [SETUP.md](SETUP.md) for platform-specific setup, health checks, and logging instructions.

See the [engineering guide](docs/README.md) for architecture, security practices, module responsibilities, and known limitations.
