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

From the repository root:

```text
cargo run
```

Cargo installs the dependencies, builds the application, and starts the server on:

```text
http://127.0.0.1:8080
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
