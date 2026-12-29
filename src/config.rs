use std::{env, io, time::Duration};

use crate::limits::{
    DEFAULT_REQUEST_BODY_LIMIT_BYTES, DEFAULT_SSE_FRAME_LIMIT_BYTES,
    DEFAULT_UPSTREAM_RESPONSE_LIMIT_BYTES, MAX_REQUEST_BODY_LIMIT_BYTES, MAX_SSE_FRAME_LIMIT_BYTES,
    MAX_UPSTREAM_RESPONSE_LIMIT_BYTES,
};

pub const DEFAULT_OPENAI_MODEL: &str = "gpt-6-luna";
pub const DEFAULT_MAX_COMPLETION_TOKENS: u32 = 4_096;
pub const HARD_MAX_COMPLETION_TOKENS: u32 = 128_000;
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 8080;
pub const DEFAULT_UPSTREAM_CONNECT_TIMEOUT_SECONDS: u64 = 10;
pub const DEFAULT_UPSTREAM_REQUEST_TIMEOUT_SECONDS: u64 = 90;

#[derive(Clone)]
pub struct RuntimeConfig {
    pub host: String,
    pub port: u16,
    pub upstream_connect_timeout: Duration,
    pub upstream_request_timeout: Duration,
    pub max_request_body_bytes: usize,
    pub max_upstream_response_bytes: usize,
    pub max_sse_frame_bytes: usize,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            host: DEFAULT_HOST.to_owned(),
            port: DEFAULT_PORT,
            upstream_connect_timeout: Duration::from_secs(DEFAULT_UPSTREAM_CONNECT_TIMEOUT_SECONDS),
            upstream_request_timeout: Duration::from_secs(DEFAULT_UPSTREAM_REQUEST_TIMEOUT_SECONDS),
            max_request_body_bytes: DEFAULT_REQUEST_BODY_LIMIT_BYTES,
            max_upstream_response_bytes: DEFAULT_UPSTREAM_RESPONSE_LIMIT_BYTES,
            max_sse_frame_bytes: DEFAULT_SSE_FRAME_LIMIT_BYTES,
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub runtime: RuntimeConfig,
    pub gateway_api_key: Option<String>,
    pub openai_api_key: Option<String>,
    pub openai_model: String,
    pub gemini_api_key: Option<String>,
    pub gemini_model: Option<String>,
    pub anthropic_api_key: Option<String>,
    pub anthropic_model: Option<String>,
    pub max_completion_tokens: u32,
}

impl Config {
    pub fn from_env() -> io::Result<Self> {
        // Local .env files are optional; environment variables take precedence.
        let _ = dotenvy::dotenv();
        let runtime = RuntimeConfig {
            host: read_host()?,
            port: read_port()?,
            upstream_connect_timeout: Duration::from_secs(read_bounded_u64(
                "UPSTREAM_CONNECT_TIMEOUT_SECONDS",
                DEFAULT_UPSTREAM_CONNECT_TIMEOUT_SECONDS,
                300,
            )),
            upstream_request_timeout: Duration::from_secs(read_bounded_u64(
                "UPSTREAM_REQUEST_TIMEOUT_SECONDS",
                DEFAULT_UPSTREAM_REQUEST_TIMEOUT_SECONDS,
                3_600,
            )),
            max_request_body_bytes: read_bounded_usize(
                "MAX_REQUEST_BODY_BYTES",
                DEFAULT_REQUEST_BODY_LIMIT_BYTES,
                MAX_REQUEST_BODY_LIMIT_BYTES,
            ),
            max_upstream_response_bytes: read_bounded_usize(
                "MAX_UPSTREAM_RESPONSE_BYTES",
                DEFAULT_UPSTREAM_RESPONSE_LIMIT_BYTES,
                MAX_UPSTREAM_RESPONSE_LIMIT_BYTES,
            ),
            max_sse_frame_bytes: read_bounded_usize(
                "MAX_SSE_FRAME_BYTES",
                DEFAULT_SSE_FRAME_LIMIT_BYTES,
                MAX_SSE_FRAME_LIMIT_BYTES,
            ),
        };
        let gateway_api_key = env::var("GATEWAY_API_KEY")
            .ok()
            .and_then(normalize_secret)
            .filter(|key| key.len() >= 32);
        let openai_api_key = env::var("OPENAI_API_KEY").ok().and_then(normalize_secret);
        let gemini_api_key = env::var("GEMINI_API_KEY").ok().and_then(normalize_secret);
        let gemini_model = env::var("GEMINI_MODEL")
            .ok()
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty());
        let anthropic_api_key = env::var("ANTHROPIC_API_KEY")
            .ok()
            .and_then(normalize_secret);
        let anthropic_model = env::var("ANTHROPIC_MODEL")
            .ok()
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty());
        let openai_model = env::var("OPENAI_MODEL")
            .ok()
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| DEFAULT_OPENAI_MODEL.to_owned());
        let max_completion_tokens = match env::var("MAX_COMPLETION_TOKENS") {
            Ok(value) => match value.parse::<u32>() {
                Ok(value) if (1..=HARD_MAX_COMPLETION_TOKENS).contains(&value) => value,
                _ => {
                    tracing::warn!(
                        default = DEFAULT_MAX_COMPLETION_TOKENS,
                        maximum = HARD_MAX_COMPLETION_TOKENS,
                        "Ignoring invalid MAX_COMPLETION_TOKENS value"
                    );
                    DEFAULT_MAX_COMPLETION_TOKENS
                }
            },
            Err(env::VarError::NotPresent) => DEFAULT_MAX_COMPLETION_TOKENS,
            Err(env::VarError::NotUnicode(_)) => {
                tracing::warn!(
                    default = DEFAULT_MAX_COMPLETION_TOKENS,
                    "Ignoring non-Unicode MAX_COMPLETION_TOKENS value"
                );
                DEFAULT_MAX_COMPLETION_TOKENS
            }
        };

        Ok(Self {
            runtime,
            gateway_api_key,
            openai_api_key,
            openai_model,
            gemini_api_key,
            gemini_model,
            anthropic_api_key,
            anthropic_model,
            max_completion_tokens,
        })
    }
}

fn read_host() -> io::Result<String> {
    match env::var("HOST") {
        Ok(host) if !host.trim().is_empty() => Ok(host.trim().to_owned()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "HOST must not be empty",
        )),
        Err(env::VarError::NotPresent) => Ok(DEFAULT_HOST.to_owned()),
        Err(env::VarError::NotUnicode(_)) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "HOST must be valid Unicode",
        )),
    }
}

fn read_port() -> io::Result<u16> {
    match env::var("PORT") {
        Ok(value) => parse_port(&value).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "PORT must be an integer from 1 through 65535",
            )
        }),
        Err(env::VarError::NotPresent) => Ok(DEFAULT_PORT),
        Err(env::VarError::NotUnicode(_)) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "PORT must be valid Unicode",
        )),
    }
}

fn parse_port(value: &str) -> Option<u16> {
    value.parse::<u16>().ok().filter(|port| *port > 0)
}

fn read_bounded_u64(name: &str, default: u64, maximum: u64) -> u64 {
    match env::var(name) {
        Ok(value) => match value.parse::<u64>() {
            Ok(value) if (1..=maximum).contains(&value) => value,
            _ => {
                tracing::warn!(
                    setting = name,
                    default,
                    maximum,
                    "Ignoring invalid runtime setting"
                );
                default
            }
        },
        Err(env::VarError::NotPresent) => default,
        Err(env::VarError::NotUnicode(_)) => {
            tracing::warn!(
                setting = name,
                default,
                "Ignoring non-Unicode runtime setting"
            );
            default
        }
    }
}

fn read_bounded_usize(name: &str, default: usize, maximum: usize) -> usize {
    match env::var(name) {
        Ok(value) => match parse_bounded_usize(&value, maximum) {
            Some(value) => value,
            None => {
                tracing::warn!(
                    setting = name,
                    default,
                    maximum,
                    "Ignoring invalid runtime setting"
                );
                default
            }
        },
        Err(env::VarError::NotPresent) => default,
        Err(env::VarError::NotUnicode(_)) => {
            tracing::warn!(
                setting = name,
                default,
                "Ignoring non-Unicode runtime setting"
            );
            default
        }
    }
}

fn parse_bounded_usize(value: &str, maximum: usize) -> Option<usize> {
    value
        .parse::<usize>()
        .ok()
        .filter(|value| (1..=maximum).contains(value))
}

/// Trims configured credentials and treats example placeholders as absent.
fn normalize_secret(value: String) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.to_ascii_lowercase().starts_with("replace-with-") {
        None
    } else {
        Some(value.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_secret, parse_bounded_usize, parse_port};

    #[test]
    fn rejects_empty_and_example_provider_keys() {
        for value in [
            "",
            "   ",
            "replace-with-your-openai-api-key",
            "replace-with-your-gemini-api-key",
            "replace-with-your-anthropic-api-key",
        ] {
            assert_eq!(normalize_secret(value.to_owned()), None, "{value:?}");
        }
    }

    #[test]
    fn placeholder_prefix_check_is_case_insensitive() {
        assert_eq!(normalize_secret("Replace-With-example".into()), None);
    }

    #[test]
    fn trims_and_keeps_configured_credentials() {
        assert_eq!(
            normalize_secret("  sk-provider-secret  ".into()),
            Some("sk-provider-secret".into())
        );
    }

    #[test]
    fn validates_port_and_bounded_runtime_limits() {
        assert_eq!(parse_port("8080"), Some(8080));
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port("65536"), None);
        assert_eq!(parse_port("invalid"), None);

        assert_eq!(parse_bounded_usize("1024", 2048), Some(1024));
        assert_eq!(parse_bounded_usize("0", 2048), None);
        assert_eq!(parse_bounded_usize("2049", 2048), None);
    }
}
