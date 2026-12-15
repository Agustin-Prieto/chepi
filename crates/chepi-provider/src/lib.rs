//! Provider connections → strands Models (design §6 provider.rs, §8):
//! OpenRouter and any OpenAI-compatible endpoint through the `openai`
//! feature (Chat Completions + `base_url`), Anthropic through its feature;
//! a connection kind no shipped adapter covers is rejected with a clear
//! error. Credentials are read through the `KeySource` port at call time
//! and never stored, logged or printed.

pub mod provider;
