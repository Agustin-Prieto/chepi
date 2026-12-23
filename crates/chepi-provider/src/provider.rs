//! chepi provider connections → strands `Model` (design §6 provider.rs,
//! §8). The mapping is one function per shipped provider; anything else
//! fails with a clear error naming the provider.

use std::collections::HashMap;
use std::sync::Arc;

use strands::models::Model;
use strands::models::anthropic::{AnthropicModel, AnthropicModelOptions};
use strands::models::openai::{
    ApiKey, OpenAIApi, OpenAIClientConfig, OpenAIModel, OpenAIModelOptions,
};

use chepi_core::domain::{Bot, Brain, ConnectionKind, ProviderConnection};
use chepi_core::ids::ConnectionId;
use chepi_port::keys::KeySource;

/// The model seam the runtime injects (same signature as
/// `chepi_runtime::ModelSeam`; type aliases are transparent, so a factory
/// from here plugs straight into `RuntimeDeps.model`).
pub type ModelFactory = Arc<dyn Fn(&Bot) -> strands::Result<Arc<dyn Model>> + Send + Sync>;

/// OpenRouter speaks the OpenAI Chat Completions protocol; this is the
/// recorded base URL the fixture tests pin (no network in tests).
pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";

/// The keychain/key-file services chepi stores provider keys under.
pub mod key_services {
    pub const OPENROUTER: &str = "openrouter";
    pub const OPENAI_COMPATIBLE: &str = "openai-compatible";
    pub const ANTHROPIC: &str = "anthropic";
}

/// Builds the strands `Model` a brain pins: the connection's endpoint with
/// the key from `keys`, the model id and generation params (temperature,
/// max_tokens) from the brain.
pub fn build_model(
    connection: &ProviderConnection,
    brain: &Brain,
    keys: &dyn KeySource,
) -> strands::Result<Arc<dyn Model>> {
    match &connection.kind {
        ConnectionKind::OpenRouter => {
            let key = read_key(keys, key_services::OPENROUTER, &connection.account)?;
            Ok(Arc::new(openai_model(OPENROUTER_BASE_URL, brain, &key)?))
        }
        ConnectionKind::OpenAiCompatible { base_url } => {
            let key = read_key(keys, key_services::OPENAI_COMPATIBLE, &connection.account)?;
            Ok(Arc::new(openai_model(base_url, brain, &key)?))
        }
        ConnectionKind::Anthropic => {
            let key = read_key(keys, key_services::ANTHROPIC, &connection.account)?;
            Ok(Arc::new(anthropic_model(brain, &key)?))
        }
        ConnectionKind::Unmapped(provider) => Err(strands::Error::other(format!(
            "connection \"{}\" is a \"{provider}\" provider: no adapter yet",
            connection.id
        ))),
    }
}

/// Reads the key through the port; the error keeps service and account but
/// never carries the key itself.
fn read_key(keys: &dyn KeySource, service: &str, account: &str) -> strands::Result<String> {
    keys.get(service, account)
        .map_err(|error| strands::Error::other(error.to_string()))
}

/// An OpenAI Chat Completions model at `base_url` (OpenRouter is one).
fn openai_model(base_url: &str, brain: &Brain, key: &str) -> strands::Result<OpenAIModel> {
    let builder = OpenAIModelOptions::builder()
        .api(OpenAIApi::Chat)
        .model_id(brain.model.clone())
        .api_key(ApiKey::Key(key.to_string()))
        .maybe_temperature(brain.params.temperature)
        .maybe_max_tokens(brain.params.max_tokens);
    let options = builder
        .client_config(OpenAIClientConfig::builder().base_url(base_url).build())
        .build_options();
    OpenAIModel::new(options)
}

/// An Anthropic Messages API model; the options builder builds the model.
fn anthropic_model(brain: &Brain, key: &str) -> strands::Result<AnthropicModel> {
    let builder = AnthropicModelOptions::builder()
        .model_id(brain.model.clone())
        .api_key(key.to_string())
        .maybe_temperature(brain.params.temperature)
        .maybe_max_tokens(brain.params.max_tokens);
    builder.build()
}

/// Resolves every bot's brain onto its registered connection: the
/// `ModelSeam` the engine injects (design §6 provider.rs).
pub struct ProviderModels {
    connections: HashMap<ConnectionId, ProviderConnection>,
    keys: Arc<dyn KeySource>,
}

impl ProviderModels {
    pub fn new(keys: Arc<dyn KeySource>) -> Self {
        Self {
            connections: HashMap::new(),
            keys,
        }
    }

    /// Registers one connection (test and daemon setup).
    pub fn with_connection(mut self, connection: ProviderConnection) -> Self {
        self.connections.insert(connection.id.clone(), connection);
        self
    }

    /// The runtime's model seam: resolves each bot's brain onto its
    /// registered connection.
    pub fn seam(self) -> ModelFactory {
        let connections = Arc::new(self.connections);
        let keys = self.keys;
        Arc::new(move |bot: &Bot| {
            let brain = bot
                .brain
                .as_ref()
                .ok_or_else(|| strands::Error::other(format!("bot \"{}\" has no brain", bot.id)))?;
            let connection = connections.get(&brain.connection).ok_or_else(|| {
                strands::Error::other(format!(
                    "unknown provider connection \"{}\" for bot \"{}\"",
                    brain.connection, bot.id
                ))
            })?;
            build_model(connection, brain, keys.as_ref())
        })
    }
}

/// Sends a one-token request through a bare agent over the connection's
/// model: the connection test used by the daemon (the daemon never
/// touches strands itself; package 3 S6).
pub async fn ping(
    connection: &ProviderConnection,
    model: Option<String>,
    keys: &dyn chepi_port::keys::KeySource,
) -> Result<(), String> {
    if matches!(
        connection.kind,
        chepi_core::domain::ConnectionKind::Unmapped(_)
    ) {
        return Err("this provider has no adapter yet".to_string());
    }
    let brain = chepi_core::domain::Brain {
        connection: connection.id.clone(),
        model: model.unwrap_or_else(|| "default".to_string()),
        params: Default::default(),
    };
    let model = build_model(connection, &brain, keys).map_err(|error| error.to_string())?;
    let mut agent = strands::Agent::builder()
        .model(model)
        .printer(false)
        .build()
        .map_err(|error| error.to_string())?;
    agent
        .invoke("Reply with exactly: ok")
        .await
        .map_err(|error| error.to_string())?;
    agent.shutdown().await.map_err(|error| error.to_string())?;
    Ok(())
}

/// The daemon's model seam over ALL of the store's connections (package
/// 3 S6): resolved at call time, so connections created through the API
/// are immediately usable. The daemon never touches strands itself.
pub fn store_seam(
    store: &Arc<chepi_store::Store>,
    keys: Arc<dyn chepi_port::keys::KeySource>,
) -> ModelFactory {
    let store = Arc::clone(store);
    Arc::new(move |bot: &Bot| {
        let connections = store
            .list_connections()
            .map_err(|error| strands::Error::other(error.to_string()))?;
        let mut providers = ProviderModels::new(Arc::clone(&keys));
        for connection in connections {
            providers = providers.with_connection(connection);
        }
        providers.seam()(bot)
    })
}

#[cfg(test)]
mod tests {
    use chepi_core::domain::{Brain, BrainParams, ConnectionKind};
    use chepi_port::fakes::FakeKeySource;

    use super::*;

    fn brain() -> Brain {
        Brain {
            connection: ConnectionId::new("openrouter"),
            model: "openai/gpt-oss-120b".to_string(),
            params: BrainParams {
                temperature: Some(0.7),
                max_tokens: Some(512),
            },
        }
    }

    fn connection(kind: ConnectionKind) -> ProviderConnection {
        ProviderConnection {
            id: ConnectionId::new("openrouter"),
            kind,
            label: "OpenRouter".to_string(),
            account: "default".to_string(),
        }
    }

    #[test]
    fn openrouter_builds_a_chat_model_with_the_brains_params() {
        let keys = FakeKeySource::new().with_key("openrouter", "default", "sk-or-test");
        let model = build_model(&connection(ConnectionKind::OpenRouter), &brain(), &keys).unwrap();
        let config = model.get_config();
        assert_eq!(config.model_id.as_deref(), Some("openai/gpt-oss-120b"));
        assert_eq!(config.max_tokens, Some(512));
        assert_eq!(config.temperature, Some(0.7));
        assert_eq!(model.model_id().as_deref(), Some("openai/gpt-oss-120b"));
    }

    #[test]
    fn openai_compatible_builds_a_model_the_same_way() {
        let keys = FakeKeySource::new().with_key("openai-compatible", "default", "sk-x-test");
        let mut brain = brain();
        brain.connection = ConnectionId::new("self-hosted");
        brain.params = BrainParams {
            temperature: None,
            max_tokens: Some(256),
        };
        let model = build_model(
            &connection(ConnectionKind::OpenAiCompatible {
                base_url: "http://127.0.0.1:9/v1".to_string(),
            }),
            &brain,
            &keys,
        )
        .unwrap();
        let config = model.get_config();
        assert_eq!(config.model_id.as_deref(), Some("openai/gpt-oss-120b"));
        assert_eq!(config.max_tokens, Some(256));
        // Unset params stay unset: the provider default applies.
        assert_eq!(config.temperature, None);
    }

    #[test]
    fn anthropic_builds_a_model_with_the_brains_params() {
        let keys = FakeKeySource::new().with_key("anthropic", "default", "sk-ant-test");
        let model = build_model(&connection(ConnectionKind::Anthropic), &brain(), &keys).unwrap();
        let config = model.get_config();
        assert_eq!(config.model_id.as_deref(), Some("openai/gpt-oss-120b"));
        assert_eq!(config.max_tokens, Some(512));
        assert_eq!(config.temperature, Some(0.7));
    }

    #[test]
    fn unmapped_connections_are_rejected_with_a_clear_error() {
        let keys = FakeKeySource::new().with_key("google", "default", "g-key");
        let error = match build_model(
            &connection(ConnectionKind::Unmapped("google".to_string())),
            &brain(),
            &keys,
        ) {
            Err(error) => error,
            Ok(_) => panic!("build_model must reject an unmapped connection"),
        };
        assert!(error.to_string().contains("google"), "{}", error);
        assert!(error.to_string().contains("no adapter"), "{}", error);
    }

    #[test]
    fn a_missing_key_is_a_clear_error_naming_the_service() {
        let keys = FakeKeySource::new();
        let error = match build_model(&connection(ConnectionKind::OpenRouter), &brain(), &keys) {
            Err(error) => error,
            Ok(_) => panic!("build_model must reject a missing key"),
        };
        assert!(error.to_string().contains("openrouter"), "{}", error);
    }

    #[test]
    fn the_model_options_debug_redacts_the_key() {
        // The same options construction build_model uses: their Debug output
        // must never carry the key (strands redacts credential headers and
        // keys; chepi's own types never hold one).
        let options = OpenAIModelOptions::builder()
            .api(OpenAIApi::Chat)
            .model_id("openai/gpt-oss-120b")
            .temperature(0.7)
            .max_tokens(512u64)
            .api_key(ApiKey::Key("sk-or-very-secret".to_string()))
            .client_config(
                OpenAIClientConfig::builder()
                    .base_url(OPENROUTER_BASE_URL)
                    .build(),
            )
            .build_options();
        let debug = format!("{options:?}");
        assert!(!debug.contains("sk-or-very-secret"), "{debug}");
    }

    #[test]
    fn the_seam_resolves_the_brain_onto_its_connection() {
        let keys = FakeKeySource::new().with_key("openrouter", "default", "sk-or-test");
        let seam = ProviderModels::new(Arc::new(keys))
            .with_connection(connection(ConnectionKind::OpenRouter))
            .seam();
        let mut bot = Bot {
            id: chepi_core::ids::BotId::new("b1"),
            name: "Engineer".to_string(),
            color: "#7c5cff".to_string(),
            instructions: String::new(),
            enabled: true,
            brain: Some(brain()),
            runtime: chepi_core::domain::RuntimeKind::Chepi,
            computer: None,
            tools: Vec::new(),
        };
        let model = seam(&bot).unwrap();
        assert_eq!(model.model_id().as_deref(), Some("openai/gpt-oss-120b"));

        // A bot without a brain is a clear error, not a panic.
        bot.brain = None;
        assert!(seam(&bot).is_err());
    }

    #[test]
    fn the_seam_rejects_an_unknown_connection() {
        let seam = ProviderModels::new(Arc::new(FakeKeySource::new())).seam();
        let mut brain = brain();
        brain.connection = ConnectionId::new("not-registered");
        let bot = Bot {
            id: chepi_core::ids::BotId::new("b1"),
            name: "Engineer".to_string(),
            color: "#7c5cff".to_string(),
            instructions: String::new(),
            enabled: true,
            brain: Some(brain),
            runtime: chepi_core::domain::RuntimeKind::Chepi,
            computer: None,
            tools: Vec::new(),
        };
        let error = match seam(&bot) {
            Err(error) => error,
            Ok(_) => panic!("the seam must reject an unknown connection"),
        };
        assert!(error.to_string().contains("not-registered"), "{}", error);
    }
}
