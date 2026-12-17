use std::env;

pub const DEFAULT_OPENAI_MODEL: &str = "gpt-6-luna";

#[derive(Clone)]
pub struct Config {
    pub gateway_api_key: Option<String>,
    pub openai_api_key: Option<String>,
    pub openai_model: String,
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
        let openai_model = env::var("OPENAI_MODEL")
            .ok()
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| DEFAULT_OPENAI_MODEL.to_owned());

        Self {
            gateway_api_key,
            openai_api_key,
            openai_model,
        }
    }
}
