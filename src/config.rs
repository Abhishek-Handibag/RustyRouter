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
pub const MAX_UPSTREAM_CONNECT_TIMEOUT_SECONDS: u64 = 300;
pub const MAX_UPSTREAM_REQUEST_TIMEOUT_SECONDS: u64 = 3_600;
const PLACEHOLDER_SECRET_PREFIX: &str = "replace-with-";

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
                MAX_UPSTREAM_CONNECT_TIMEOUT_SECONDS,
            )),
            upstream_request_timeout: Duration::from_secs(read_bounded_u64(
                "UPSTREAM_REQUEST_TIMEOUT_SECONDS",
                DEFAULT_UPSTREAM_REQUEST_TIMEOUT_SECONDS,
                MAX_UPSTREAM_REQUEST_TIMEOUT_SECONDS,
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

    pub fn validate(&self) -> io::Result<()> {
        validate_optional_secret("GATEWAY_API_KEY", self.gateway_api_key.as_deref(), 32)?;
        validate_optional_secret("OPENAI_API_KEY", self.openai_api_key.as_deref(), 1)?;
        validate_provider_pair(
            "GEMINI_API_KEY",
            self.gemini_api_key.as_deref(),
            "GEMINI_MODEL",
            self.gemini_model.as_deref(),
        )?;
        validate_provider_pair(
            "ANTHROPIC_API_KEY",
            self.anthropic_api_key.as_deref(),
            "ANTHROPIC_MODEL",
            self.anthropic_model.as_deref(),
        )?;

        if self.openai_model.trim().is_empty() {
            return Err(invalid_config("OPENAI_MODEL must not be empty"));
        }
        if self.max_completion_tokens == 0
            || self.max_completion_tokens > HARD_MAX_COMPLETION_TOKENS
        {
            return Err(invalid_config(
                "MAX_COMPLETION_TOKENS must be from 1 through 128000",
            ));
        }
        if self.runtime.host.trim().is_empty() || self.runtime.host.trim() != self.runtime.host {
            return Err(invalid_config(
                "HOST must not be empty or contain surrounding whitespace",
            ));
        }
        if self.runtime.port == 0 {
            return Err(invalid_config("PORT must be from 1 through 65535"));
        }
        if !duration_in_seconds_range(
            self.runtime.upstream_connect_timeout,
            MAX_UPSTREAM_CONNECT_TIMEOUT_SECONDS,
        ) {
            return Err(invalid_config(
                "UPSTREAM_CONNECT_TIMEOUT_SECONDS must be from 1 through 300",
            ));
        }
        if !duration_in_seconds_range(
            self.runtime.upstream_request_timeout,
            MAX_UPSTREAM_REQUEST_TIMEOUT_SECONDS,
        ) {
            return Err(invalid_config(
                "UPSTREAM_REQUEST_TIMEOUT_SECONDS must be from 1 through 3600",
            ));
        }
        if !(1..=MAX_REQUEST_BODY_LIMIT_BYTES).contains(&self.runtime.max_request_body_bytes) {
            return Err(invalid_config(
                "MAX_REQUEST_BODY_BYTES must be from 1 through 16777216",
            ));
        }
        if !(1..=MAX_UPSTREAM_RESPONSE_LIMIT_BYTES)
            .contains(&self.runtime.max_upstream_response_bytes)
        {
            return Err(invalid_config(
                "MAX_UPSTREAM_RESPONSE_BYTES must be from 1 through 67108864",
            ));
        }
        if !(1..=MAX_SSE_FRAME_LIMIT_BYTES).contains(&self.runtime.max_sse_frame_bytes) {
            return Err(invalid_config(
                "MAX_SSE_FRAME_BYTES must be from 1 through 16777216",
            ));
        }

        Ok(())
    }
}

fn validate_provider_pair(
    key_name: &'static str,
    api_key: Option<&str>,
    model_name: &'static str,
    model: Option<&str>,
) -> io::Result<()> {
    match (api_key, model) {
        (None, None) => Ok(()),
        (Some(api_key), Some(model)) => {
            validate_optional_secret(key_name, Some(api_key), 1)?;
            if model.trim().is_empty() {
                return Err(invalid_config(format!("{model_name} must not be empty")));
            }
            Ok(())
        }
        (Some(_), None) => Err(invalid_config(format!("{key_name} requires {model_name}"))),
        (None, Some(_)) => Err(invalid_config(format!("{model_name} requires {key_name}"))),
    }
}

fn validate_optional_secret(
    name: &'static str,
    value: Option<&str>,
    min_length: usize,
) -> io::Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.trim() != value || value.trim().len() < min_length || is_placeholder_secret(value) {
        return Err(invalid_config(format!("{name} is not a usable credential")));
    }
    Ok(())
}

fn duration_in_seconds_range(value: Duration, maximum_seconds: u64) -> bool {
    value >= Duration::from_secs(1) && value <= Duration::from_secs(maximum_seconds)
}

fn invalid_config(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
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
    if value.is_empty() || is_placeholder_secret(value) {
        None
    } else {
        Some(value.to_owned())
    }
}

fn is_placeholder_secret(value: &str) -> bool {
    value
        .trim()
        .get(..PLACEHOLDER_SECRET_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PLACEHOLDER_SECRET_PREFIX))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        Config, RuntimeConfig, is_placeholder_secret, normalize_secret, parse_bounded_usize,
        parse_port,
    };

    fn valid_config() -> Config {
        Config {
            runtime: RuntimeConfig::default(),
            gateway_api_key: Some("rusty-router-test-token-with-32-bytes-minimum".to_owned()),
            openai_api_key: Some("sk-openai-test".to_owned()),
            openai_model: "gpt-test".to_owned(),
            gemini_api_key: None,
            gemini_model: None,
            anthropic_api_key: None,
            anthropic_model: None,
            max_completion_tokens: 4096,
        }
    }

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
        assert!(is_placeholder_secret("  RePlAcE-wItH-example  "));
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

    #[test]
    fn config_validation_rejects_partial_provider_pairs() {
        let mut config = valid_config();
        config.gemini_api_key = Some("gemini-test-key".to_owned());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("GEMINI_MODEL")
        );

        let mut config = valid_config();
        config.gemini_model = Some("gemini-test".to_owned());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("GEMINI_API_KEY")
        );

        let mut config = valid_config();
        config.anthropic_api_key = Some("anthropic-test-key".to_owned());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("ANTHROPIC_MODEL")
        );

        let mut config = valid_config();
        config.anthropic_model = Some("claude-test".to_owned());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("ANTHROPIC_API_KEY")
        );
    }

    #[test]
    fn config_validation_rejects_invalid_keys_and_runtime_values() {
        let mut config = valid_config();
        config.openai_api_key = Some("replace-with-openai-key".to_owned());
        assert!(config.validate().is_err());

        let mut config = valid_config();
        config.gemini_api_key = Some("replace-with-gemini-key".to_owned());
        config.gemini_model = Some("gemini-test".to_owned());
        assert!(config.validate().is_err());

        let mut config = valid_config();
        config.runtime.upstream_request_timeout = Duration::ZERO;
        assert!(config.validate().is_err());

        let mut config = valid_config();
        config.runtime.max_sse_frame_bytes = 0;
        assert!(config.validate().is_err());
    }

    #[test]
    fn config_validation_accepts_complete_optional_provider_pairs() {
        let mut config = valid_config();
        config.gemini_api_key = Some("gemini-test-key".to_owned());
        config.gemini_model = Some("gemini-test".to_owned());
        config.anthropic_api_key = Some("anthropic-test-key".to_owned());
        config.anthropic_model = Some("claude-test".to_owned());
        assert!(config.validate().is_ok());
    }
}
