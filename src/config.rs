use std::env;

pub const DEFAULT_OPENAI_MODEL: &str = "gpt-6-luna";
pub const DEFAULT_MAX_COMPLETION_TOKENS: u32 = 4_096;
pub const HARD_MAX_COMPLETION_TOKENS: u32 = 128_000;

#[derive(Clone)]
pub struct Config {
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
    pub fn from_env() -> Self {
        // Local .env files are optional; environment variables take precedence.
        let _ = dotenvy::dotenv();
        let gateway_api_key = env::var("GATEWAY_API_KEY")
            .ok()
            .map(|key| key.trim().to_owned())
            .filter(|key| key.len() >= 32 && !key.starts_with("replace-with-"));
        let openai_api_key = env::var("OPENAI_API_KEY")
            .ok()
            .map(|key| key.trim().to_owned())
            .filter(|key| !key.is_empty());
        let gemini_api_key = env::var("GEMINI_API_KEY")
            .ok()
            .map(|key| key.trim().to_owned())
            .filter(|key| !key.is_empty());
        let gemini_model = env::var("GEMINI_MODEL")
            .ok()
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty());
        let anthropic_api_key = env::var("ANTHROPIC_API_KEY")
            .ok()
            .map(|key| key.trim().to_owned())
            .filter(|key| !key.is_empty());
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

        Self {
            gateway_api_key,
            openai_api_key,
            openai_model,
            gemini_api_key,
            gemini_model,
            anthropic_api_key,
            anthropic_model,
            max_completion_tokens,
        }
    }
}
