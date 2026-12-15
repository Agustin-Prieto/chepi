//! The `Provider` port: an LLM connection, the bot's brain.

/// One message in a provider conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderMessage {
    pub role: Role,
    pub text: String,
}

/// Who produced a conversation message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
}

/// The provider's reply for one turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderReply {
    pub text: String,
}

/// Why a provider call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderError {
    pub message: String,
}

/// A connection to an LLM provider (OpenRouter, Anthropic, Google, any
/// OpenAI-compatible endpoint). The loop never talks to a concrete LLM: it
/// goes through this port.
pub trait Provider {
    /// Produce the next assistant turn for `messages`.
    fn complete(
        &self,
        model: &str,
        messages: &[ProviderMessage],
    ) -> Result<ProviderReply, ProviderError>;
}
