# RustyRouter

RustyRouter is an OpenAI-compatible LLM gateway built with Rust, Axum, and Tokio. It currently forwards chat completions to one configured OpenAI model, supports server-sent event streaming, and protects model and completion endpoints with a bearer token.

## Features

- `POST /v1/chat/completions` with JSON and streaming responses
- `GET /v1/models` lists the configured upstream model
- Bearer token authentication for gateway API routes
- Configurable completion-token default and maximum
- Swagger UI and generated OpenAPI document
- Request validation, bounded request and buffered response sizes, and sanitized provider errors

## Quick start

Install Rust and Cargo, then copy `.env.example` to `.env` and set:

- `OPENAI_API_KEY` to your OpenAI API key
- `GATEWAY_API_KEY` to a unique, high-entropy token of at least 32 characters

The gateway-token placeholder is rejected, and the OpenAI placeholder must be replaced with a valid provider key for completions to work. `.env` is ignored by Git; keep real secrets there or in your deployment's secret manager.

Start the server:

```text
cargo run
```

It listens on `http://127.0.0.1:8080`.

## Configuration

| Variable | Default | Description |
| --- | --- | --- |
| `OPENAI_API_KEY` | unset | OpenAI credential used for upstream requests |
| `GATEWAY_API_KEY` | unset | Required bearer token for `/v1/chat/completions` and `/v1/models`; must be at least 32 characters |
| `OPENAI_MODEL` | `gpt-6-luna` | Upstream model used for all client model aliases |
| `MAX_COMPLETION_TOKENS` | `4096` | Default and maximum accepted completion token count; valid range is 1 to 128000 |
| `RUST_LOG` | `info` | Tracing log filter, such as `debug` |

If `MAX_COMPLETION_TOKENS` is invalid, the gateway logs a warning and uses `4096`. The gateway adds the configured maximum to requests that omit both `max_completion_tokens` and `max_tokens`. Requests above the configured maximum are rejected with `400`.

## API

`/health` is public. The model and chat endpoints require:

```text
Authorization: Bearer YOUR_GATEWAY_API_KEY
```

List the configured model:

```text
curl http://127.0.0.1:8080/v1/models -H "Authorization: Bearer YOUR_GATEWAY_API_KEY"
```

Create a completion:

```text
curl http://127.0.0.1:8080/v1/chat/completions -H "Authorization: Bearer YOUR_GATEWAY_API_KEY" -H "Content-Type: application/json" -d "{\"model\":\"default\",\"messages\":[{\"role\":\"user\",\"content\":\"Hello!\"}]}"
```

The request's `model` is a client-facing alias; RustyRouter sends requests to `OPENAI_MODEL`. Other Chat Completions options are forwarded. The legacy `max_tokens` option is normalized to `max_completion_tokens`.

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
```

See [SETUP.md](SETUP.md) for platform-specific setup, health checks, and logging instructions.
