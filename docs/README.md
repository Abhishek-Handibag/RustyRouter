# RustyRouter Engineering Guide

This is the maintained engineering guide for RustyRouter. Read it before changing the code. The root [`AGENTS.md`](../AGENTS.md) directs coding agents here at the start of repository work.

## Project overview

RustyRouter is an OpenAI-style LLM gateway implemented with Rust, Axum, and Tokio. It accepts chat-completion requests, selects a configured provider, applies gateway authentication and completion-token limits, and returns JSON or server-sent events.

## Current features

- `GET /health` is public.
- `GET /v1/models` requires a gateway bearer token and lists configured providers that have both a model and provider key.
- `GET /v1/models/{model_id}` requires a gateway bearer token and returns one advertised model or a generic `404`. URL-encode `/` in provider-prefixed model IDs.
- `POST /v1/chat/completions` requires a gateway bearer token. It supports buffered JSON and streamed server-sent event responses.
- Malformed JSON, JSON schema/type failures, and unsupported request content types return `400`; requests over the configured body limit (1 MiB by default) return `413`.
- Successful chat responses include an `x-request-id` header. Usage is normalized to `prompt_tokens`, `completion_tokens`, and `total_tokens`; records are written to `info` tracing logs with request ID, provider, and configured model, without prompt or completion content.
- For streamed requests, set `stream_options.include_usage` to `true` to receive the final usage chunk. The gateway requests usage from compatible providers for metering and removes usage fields from the client stream unless this option is enabled.
- Swagger UI is served at `/swagger-ui`; the generated OpenAPI document is at `/api-doc/openapi.json`. Both are public. The protected operations in Swagger declare bearer authentication.
- OpenAI is the default route. A client model without a provider prefix is treated as an OpenAI alias and mapped to `OPENAI_MODEL`.
- Explicit provider model IDs are selected by prefix and must match the configured model exactly: `gemini/<GEMINI_MODEL>` and `anthropic/<ANTHROPIC_MODEL>`. `openai/<OPENAI_MODEL>` is also accepted.
- Gemini uses Google's OpenAI-compatible chat-completions endpoint. Anthropic uses its native Messages API; the provider module translates text requests and responses, including SSE events, to the gateway's OpenAI-style contract.
- Anthropic buffered and streamed completions use the same `chatcmpl-` ID normalization and a Unix-seconds `created` timestamp shared by all chunks in a stream.
- The Anthropic adapter supports text-only user/assistant conversations, leading system/developer prompts, output-token limits, stop sequences, and selected Anthropic options (`top_k`, `metadata`, `thinking`, `output_config`). Unsupported OpenAI request options, tool messages, or system/developer messages after conversation content return `400`. `temperature` and `top_p` are accepted only when omitted or set to the adapter's Anthropic defaults.
- Anthropic prompt usage includes uncached, cache-created, and cache-read input tokens so the gateway's `prompt_tokens` count reflects total input processing.
- OpenAI-compatible provider options are forwarded. The gateway accepts either `max_completion_tokens` or `max_tokens`, applies its configured default and ceiling, then preserves the selected field for OpenAI (defaulting to `max_completion_tokens`) and emits `max_tokens` to Gemini. The native Anthropic adapter sends `max_tokens`.

## Configuration

Configuration is loaded from environment variables, with `.env` loaded for local development. Real `.env` files are ignored by Git; `.env.example` contains placeholders only.

| Variable | Behavior |
| --- | --- |
| HOST, PORT | Listener host and port; default to 127.0.0.1 and 8080. Invalid or empty listener values fail startup. |
| UPSTREAM_CONNECT_TIMEOUT_SECONDS, UPSTREAM_REQUEST_TIMEOUT_SECONDS | Upstream connect and total request timeouts; default to 10 and 90 seconds, with maximums of 300 and 3,600 seconds. Invalid values log a warning and use defaults. |
| MAX_REQUEST_BODY_BYTES, MAX_UPSTREAM_RESPONSE_BYTES, MAX_SSE_FRAME_BYTES | Request, buffered upstream response, and individual SSE frame limits. Defaults are 1 MiB, 16 MiB, and 1 MiB; maximums are 16 MiB, 64 MiB, and 16 MiB. Invalid values log a warning and use defaults. |
| `GATEWAY_API_KEY` | Required for protected routes. Values shorter than 32 characters and values beginning with `replace-with-` are treated as unconfigured. |
| `OPENAI_API_KEY` | Enables the default OpenAI route when configured; empty values and values beginning with `replace-with-` are treated as unconfigured. |
| `OPENAI_MODEL` | OpenAI upstream model; defaults to `gpt-6-luna`. |
| `GEMINI_API_KEY`, `GEMINI_MODEL` | Both must be set to expose a Gemini route. Empty keys and values beginning with `replace-with-` are treated as unconfigured. |
| `ANTHROPIC_API_KEY`, `ANTHROPIC_MODEL` | Both must be set to expose the native Anthropic Messages route. Empty keys and values beginning with `replace-with-` are treated as unconfigured. |
| `MAX_COMPLETION_TOKENS` | Default and maximum output limit, from 1 through 128,000; defaults to 4,096. Invalid values log a warning and use the default. |
| `RUST_LOG` | Tracing filter; defaults to `info`. |

Placeholder prefix matching is case-insensitive. Provider routes are listed only when their provider key and model are both configured; placeholder credentials do not enable or advertise a route. Provider credentials are server-side; clients send only `GATEWAY_API_KEY`.

Gemini and Anthropic key/model pairs must each be complete or startup fails. OpenAI is optional.

## Code layout

```text
src/
  main.rs                 Runtime and process startup
  app.rs                  Axum route and middleware composition
  config.rs               Environment and .env configuration
  errors.rs               Sanitized gateway error responses
  limits.rs               Shared request and upstream response size checks
  models.rs               Request validation and API schemas
  observability.rs        Request IDs, token usage normalization, and safe usage logs
  openapi.rs              OpenAPI metadata and bearer scheme
  handlers/               One HTTP handler per endpoint
  middleware/auth.rs      Gateway bearer authentication
  providers/router.rs     Provider selection and OpenAI-compatible upstream calls
  providers/capabilities.rs Shared provider option, streaming, and tool-call policies
  providers/anthropic.rs  Native Anthropic Messages request/response and SSE translation
```

Keep `main.rs` focused on startup. Route assembly belongs in `app.rs`; handlers should translate HTTP input/output and call application/provider code. Keep request schemas and validation in `models.rs`, shared error mapping in `errors.rs`, and provider-specific behavior out of handlers.

## Security and operational practices

- Keep `.env` and provider keys out of Git. Never log credentials, authorization headers, prompt bodies, or completions.
- Gateway tokens are SHA-256 hashed at startup and compared using a constant-time digest comparison. Missing gateway configuration fails closed with `503`; invalid credentials return `401` and a bearer challenge.
- The upstream URLs are fixed in source. Do not accept an arbitrary provider URL from a client request; that would create a server-side request forgery risk.
- Provider errors are mapped to generic gateway errors. Logs may include the provider name and upstream status, but not the upstream body or request content.
- Usage logs include only the generated request ID, provider, configured model, token counts, usage availability, and stream completion state. They never include prompts, completions, credentials, or client-provided request IDs.
- Anthropic `metadata.user_id` must be an opaque, non-identifying value; do not send names, email addresses, phone numbers, or other personal information in this field.
- The HTTP client uses configurable connection and total request timeouts, defaulting to 10 and 90 seconds. Buffered upstream responses default to a 16 MiB cap. SSE frames are buffered for metering up to the configured limit, defaulting to 1 MiB each. Frames require an SSE blank-line terminator (`\n\n` or `\r\n\r\n`); oversized or unterminated frames terminate the stream with an error and are not forwarded.
- Requests default to a 1 MiB body cap. Current chat validation limits requests to 100 messages and 32,000 bytes per text message.
- `MAX_COMPLETION_TOKENS` is applied to both normal and streaming requests. It controls requested output tokens; it is not a request-rate or total-spend limit.
- When adding provider support, confirm each provider's authentication, request fields, error behavior, streaming format, and limits. Do not assume every OpenAI-compatible endpoint implements every option identically. Document provider-specific limitations.
- The Anthropic adapter uses a fixed `anthropic-version` header and a fixed API endpoint. It exposes text-only content through the gateway's current string-content schema and ignores non-text response blocks. Tool calls are not implemented.
- Do not introduce retries for a request after streamed content has reached the client. Any future retry or fallback policy must account for duplicate billing and partial responses.

## Change practices

Startup diagnostics report the effective listener, boolean provider configuration state, completion-token ceiling, timeouts, and size limits; they never print credential values.

1. Read this guide and the relevant source modules before editing.
2. Keep each feature in the module responsible for it. Avoid growing `main.rs` or adding provider logic to HTTP handlers.
3. Keep configuration explicit and bounded. Give settings safe defaults where appropriate, validate invalid values, and document the behavior.
4. Preserve the OpenAI-style external contract where practical. If a provider cannot support a field, translate it deliberately or return a clear client error rather than silently changing its meaning.
5. Keep secrets and user content out of logs and public errors. Keep outbound destinations fixed or explicitly allowlisted.
6. Update OpenAPI schemas and endpoint docs whenever request, response, authentication, or error behavior changes.
7. Update this guide for architecture, security, configuration, provider, or operational changes; update the root README and `SETUP.md` for user-facing or setup changes.
8. Format Rust code with `cargo fmt` and use `cargo check` to verify compilation. Add focused tests for behavior changes when the task and active instructions call for test work.

9. Run strict Clippy across all targets with warnings denied before considering a code change complete.

## Automated tests

Run `cargo test` before considering a behavior change complete. Tests stay local and do not call provider APIs. Current coverage includes bearer authentication, malformed requests and token limits, configured provider aliases, Anthropic request/response and SSE translation, split SSE frames and usage filtering, and request/response size boundaries.

Runtime configuration tests cover port and byte-limit validation, and the HTTP tests confirm that the configured request-body limit is applied.
Provider capability tests cover option forwarding, translation, and default-only settings.

## Known limitations and future work

- The gateway currently has one shared client key, not per-client keys or revocation.
- Request rate limits, shared Redis counters, budgets, persistent usage records, and cost estimation are not implemented. Usage is available in response fields and structured logs only.
- The Anthropic adapter supports text content and selected options; image content, tool calls, and full parity with Anthropic Messages are not implemented.
- Provider capability definitions currently cover request-option policy, streaming, and tool forwarding; capability discovery is not exposed by the API.
- The configured output-token ceiling does not limit input tokens, total request rate, or aggregate spend.
