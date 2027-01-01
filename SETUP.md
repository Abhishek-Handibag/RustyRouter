# RustyRouter Setup

## Prerequisites

- [Rust](https://rustup.rs/) with Cargo
- A supported terminal (PowerShell, Command Prompt, Terminal, or Bash)

Rust edition 2024 requires a recent Rust toolchain. Verify the tools are available:

```text
rustc --version
cargo --version
```

If Rust is not installed, install Rust with `rustup` and reopen your terminal.

## Run the application

Copy `.env.example` to `.env` and set `OPENAI_API_KEY` to your OpenAI API key and `GATEWAY_API_KEY` to a unique, high-entropy client token of at least 32 characters. Empty values and values beginning with `replace-with-` (case-insensitive) are treated as unconfigured for gateway, OpenAI, Gemini, and Anthropic keys. Protected routes remain locked until a valid gateway key is set, and placeholder provider keys do not enable or advertise provider routes. The `.env` file is ignored by Git. `OPENAI_MODEL` defaults to `gpt-6-luna`; set it in `.env` to select another OpenAI model.

`MAX_COMPLETION_TOKENS` defaults to `4096` and sets both the gateway default and maximum accepted output-token request. Set it from `1` to `128000`. Requests omitting both `max_completion_tokens` and the legacy `max_tokens` receive this default; requests exceeding it are rejected with `400`. OpenAI requests preserve the selected field (`max_completion_tokens` by default), while Gemini's OpenAI-compatible endpoint receives `max_tokens`. The native Anthropic adapter also uses `max_tokens`.

Gemini and Anthropic routes are optional. Set both the provider API key and model (`GEMINI_API_KEY` with `GEMINI_MODEL`, or `ANTHROPIC_API_KEY` with `ANTHROPIC_MODEL`) to expose that provider through `/v1/models`. Clients select a configured route with a prefixed model ID such as `gemini/<model>` or `anthropic/<model>`. Gemini uses Google's OpenAI-compatible endpoint. Anthropic uses the native Messages API and the gateway translates text responses and streaming events to the OpenAI-style response format. Anthropic text conversations, output-token limits, stop sequences, `top_k`, `metadata`, `thinking`, and `output_config` are supported. Tool calls and unsupported OpenAI options return `400`; `temperature` and `top_p` are accepted only when omitted or set to the adapter's Anthropic defaults.

Gemini and Anthropic must each be configured with both a provider key and model. A partial pair stops startup with a configuration error. OpenAI remains optional, so the gateway can run with Gemini or Anthropic alone.

From the repository root, start the server:

```text
cargo run
```

Cargo installs the dependencies, builds the application, and starts the server on the default address shown below. Set HOST and PORT in .env to change the listener. The defaults are 127.0.0.1 and 8080; containers that need to accept external traffic usually set HOST=0.0.0.0. Invalid host or port values stop startup.

Upstream connection and total request timeouts are configurable with UPSTREAM_CONNECT_TIMEOUT_SECONDS (default 10, valid range 1 to 300) and UPSTREAM_REQUEST_TIMEOUT_SECONDS (default 90, valid range 1 to 3600). Request body, buffered upstream response, and individual SSE frame limits can be set with MAX_REQUEST_BODY_BYTES (default 1 MiB, maximum 16 MiB), MAX_UPSTREAM_RESPONSE_BYTES (default 16 MiB, maximum 64 MiB), and MAX_SSE_FRAME_BYTES (default 1 MiB, maximum 16 MiB). Values must be greater than zero; invalid timeout and size-limit values log a warning and use their defaults.

Startup logs show the effective listener, configured provider state, and operational limits without printing credentials. Ctrl+C triggers graceful shutdown; Unix deployments also handle SIGTERM.

```text
http://127.0.0.1:8080
```

The gateway requires `Authorization: Bearer <GATEWAY_API_KEY>` on `/v1/chat/completions` and `/v1/models`. `/health` and the Swagger UI remain public. If `GATEWAY_API_KEY` is missing, protected requests fail closed with `503 Service Unavailable`.

List configured upstream models with the same bearer token:

```text
curl http://127.0.0.1:8080/v1/models -H "Authorization: Bearer YOUR_GATEWAY_API_KEY"
```

Fetch a model by its ID. URL-encode the slash in provider-prefixed IDs:

```text
curl http://127.0.0.1:8080/v1/models/gemini%2Fgemini-3-flash-preview -H "Authorization: Bearer YOUR_GATEWAY_API_KEY"
```

The default OpenAI route accepts the client's `model` field as an alias and sends requests to the configured `OPENAI_MODEL` upstream. Provider-prefixed model IDs select Gemini or Anthropic. Set `stream` to `true` to receive OpenAI-style server-sent events as they arrive.

Successful chat responses include an `x-request-id` header that also appears in token usage logs. Non-streaming responses return normalized `prompt_tokens`, `completion_tokens`, and `total_tokens` when the provider supplies them. For streams, add `"stream_options":{"include_usage":true}` to receive the final usage chunk. Usage logs contain only the request ID, provider, configured model, token counts, and stream completion state; usage data is not persisted.

Each complete SSE frame is buffered for metering up to 1 MiB by default; MAX_SSE_FRAME_BYTES changes that limit. Frames must end with an SSE blank line (`\n\n` or `\r\n\r\n`). An oversized frame or an upstream stream that ends before its frame terminator produces a stream error without forwarding the partial frame.

For example, send a chat request with `model` set to any client-facing alias:

```text
curl http://127.0.0.1:8080/v1/chat/completions -H "Authorization: Bearer YOUR_GATEWAY_API_KEY" -H "Content-Type: application/json" -d "{\"model\":\"default\",\"messages\":[{\"role\":\"user\",\"content\":\"Hello!\"}]}"
```

For a streamed response, add `-N` to disable curl's output buffering and set `stream` to `true`:

```text
curl -N http://127.0.0.1:8080/v1/chat/completions -H "Authorization: Bearer YOUR_GATEWAY_API_KEY" -H "Content-Type: application/json" -d "{\"model\":\"default\",\"stream\":true,\"messages\":[{\"role\":\"user\",\"content\":\"Hello!\"}]}"
```

## Verify the server

Check the health endpoint:

```text
curl http://127.0.0.1:8080/health
```

On macOS or Linux, `curl` works the same way. If `curl` is unavailable on Windows, open `http://127.0.0.1:8080/health` in a browser instead.

The expected response is:

```text
RustyRouter is healthy!
```

## Interactive API documentation

With the server running, open Swagger UI at:

```text
http://127.0.0.1:8080/swagger-ui
```

The generated OpenAPI document is available at:

```text
http://127.0.0.1:8080/api-doc/openapi.json
```

You can also open `http://127.0.0.1:8080/health` in a browser.

## Development commands

Build without starting the server:

```text
cargo build
```

Run tests:

```text
cargo test
```

Check source code without a full build:

```text
cargo check
```

Run strict lint checks:

```text
cargo clippy --all-targets -- -D warnings
```

## Logging

The default log level is `info`. Override it with `RUST_LOG`:

**PowerShell**

```powershell
$env:RUST_LOG="debug"
cargo run
```

```powershell
Remove-Item Env:RUST_LOG
```

**Command Prompt**

```bat
set RUST_LOG=debug
cargo run
set RUST_LOG=
```

**macOS or Linux**

```bash
RUST_LOG=debug cargo run
```
