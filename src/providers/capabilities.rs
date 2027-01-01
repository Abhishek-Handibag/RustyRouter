#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RequestOptionBehavior {
    Forward,
    Translate,
    DefaultOnly(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RequestOptionCapability {
    pub name: &'static str,
    pub behavior: RequestOptionBehavior,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnknownOptionPolicy {
    ForwardToProvider,
    Reject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolCallSupport {
    ForwardToProvider,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionTokenMapping {
    OpenAiEither,
    MaxTokens,
}

#[derive(Clone, Copy, Debug)]
pub struct ProviderCapabilities {
    pub name: &'static str,
    pub supports_streaming: bool,
    pub tool_calls: ToolCallSupport,
    pub completion_token_mapping: CompletionTokenMapping,
    pub unknown_option_policy: UnknownOptionPolicy,
    pub request_options: &'static [RequestOptionCapability],
}

impl ProviderCapabilities {
    pub fn allows_request_option(&self, name: &str) -> bool {
        self.unknown_option_policy == UnknownOptionPolicy::ForwardToProvider
            || self
                .request_options
                .iter()
                .any(|option| option.name == name)
    }

    pub fn request_option(&self, name: &str) -> Option<RequestOptionBehavior> {
        self.request_options
            .iter()
            .find(|option| option.name == name)
            .map(|option| option.behavior)
    }
}

const NO_EXPLICIT_OPTIONS: &[RequestOptionCapability] = &[];
const ANTHROPIC_REQUEST_OPTIONS: &[RequestOptionCapability] = &[
    RequestOptionCapability {
        name: "max_tokens",
        behavior: RequestOptionBehavior::Translate,
    },
    RequestOptionCapability {
        name: "stop",
        behavior: RequestOptionBehavior::Translate,
    },
    RequestOptionCapability {
        name: "temperature",
        behavior: RequestOptionBehavior::DefaultOnly(1.0),
    },
    RequestOptionCapability {
        name: "top_p",
        behavior: RequestOptionBehavior::DefaultOnly(0.99),
    },
    RequestOptionCapability {
        name: "top_k",
        behavior: RequestOptionBehavior::Forward,
    },
    RequestOptionCapability {
        name: "metadata",
        behavior: RequestOptionBehavior::Forward,
    },
    RequestOptionCapability {
        name: "thinking",
        behavior: RequestOptionBehavior::Forward,
    },
    RequestOptionCapability {
        name: "output_config",
        behavior: RequestOptionBehavior::Forward,
    },
];

pub const OPENAI_CAPABILITIES: ProviderCapabilities = ProviderCapabilities {
    name: "openai",
    supports_streaming: true,
    tool_calls: ToolCallSupport::ForwardToProvider,
    completion_token_mapping: CompletionTokenMapping::OpenAiEither,
    unknown_option_policy: UnknownOptionPolicy::ForwardToProvider,
    request_options: NO_EXPLICIT_OPTIONS,
};

pub const GEMINI_CAPABILITIES: ProviderCapabilities = ProviderCapabilities {
    name: "gemini",
    supports_streaming: true,
    tool_calls: ToolCallSupport::ForwardToProvider,
    completion_token_mapping: CompletionTokenMapping::MaxTokens,
    unknown_option_policy: UnknownOptionPolicy::ForwardToProvider,
    request_options: NO_EXPLICIT_OPTIONS,
};

pub const ANTHROPIC_CAPABILITIES: ProviderCapabilities = ProviderCapabilities {
    name: "anthropic",
    supports_streaming: true,
    tool_calls: ToolCallSupport::Unsupported,
    completion_token_mapping: CompletionTokenMapping::MaxTokens,
    unknown_option_policy: UnknownOptionPolicy::Reject,
    request_options: ANTHROPIC_REQUEST_OPTIONS,
};

#[cfg(test)]
mod tests {
    use super::{
        ANTHROPIC_CAPABILITIES, CompletionTokenMapping, GEMINI_CAPABILITIES, OPENAI_CAPABILITIES,
        RequestOptionBehavior, ToolCallSupport,
    };

    #[test]
    fn anthropic_options_and_tool_support_are_declared_once() {
        assert_eq!(
            ANTHROPIC_CAPABILITIES.tool_calls,
            ToolCallSupport::Unsupported
        );
        assert!(!ANTHROPIC_CAPABILITIES.allows_request_option("tools"));
        assert_eq!(
            ANTHROPIC_CAPABILITIES.request_option("top_k"),
            Some(RequestOptionBehavior::Forward)
        );
        assert_eq!(
            ANTHROPIC_CAPABILITIES.request_option("temperature"),
            Some(RequestOptionBehavior::DefaultOnly(1.0))
        );
    }

    #[test]
    fn compatible_provider_options_are_forwarded() {
        assert!(OPENAI_CAPABILITIES.allows_request_option("provider_option"));
    }

    #[test]
    fn providers_declare_their_completion_token_mapping() {
        assert_eq!(
            OPENAI_CAPABILITIES.completion_token_mapping,
            CompletionTokenMapping::OpenAiEither
        );
        assert_eq!(
            GEMINI_CAPABILITIES.completion_token_mapping,
            CompletionTokenMapping::MaxTokens
        );
        assert_eq!(
            ANTHROPIC_CAPABILITIES.completion_token_mapping,
            CompletionTokenMapping::MaxTokens
        );
    }
}
