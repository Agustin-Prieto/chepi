//! The first real conversation (S1, T6): two turns with a bot whose brain
//! is an OpenRouter connection, through `StrandsRuntime`, asserting
//! non-empty replies. Needs a real OpenRouter key in the OS keychain —
//! service `openrouter`, account `$CHEPI_OPENROUTER_ACCOUNT` (default
//! `default`) — so it is `#[ignore]` and skipped clearly when the key is
//! absent.
//!
//! Run (after the owner's key is installed in the keychain, e.g. via
//! `security add-generic-password -s openrouter -a default -w` on macOS or
//! `secret-tool store service openrouter account default` with libsecret):
//!
//! ```text
//! cargo test -p chepi-provider --test live_openrouter -- --ignored --nocapture
//! ```
//!
//! Each `StrandsRuntime::execute` builds a fresh agent: the two turns here
//! prove real replies, not shared context — conversation memory across
//! runs lands with the session seam (chepi-store, a later build step).

use std::sync::Arc;

use chepi_core::domain::{
    Bot, Brain, BrainParams, ConnectionKind, ProviderConnection, RuntimeKind, Work, WorkStatus,
};
use chepi_core::ids::{BotId, ConnectionId, WorkId};
use chepi_port::computer::Computer;
use chepi_port::fakes::FakeComputer;
use chepi_port::keys::{KeySource, KeyringKeySource};
use chepi_provider::provider::{ProviderModels, key_services};
use chepi_runtime::{RuntimeDeps, StrandsRuntime};

#[ignore = "needs a real OpenRouter key in the OS keychain (service \"openrouter\")"]
#[tokio::test]
async fn openrouter_holds_a_two_turn_conversation() {
    let account =
        std::env::var("CHEPI_OPENROUTER_ACCOUNT").unwrap_or_else(|_| "default".to_string());

    // Skip clearly when there is no key: not a failure, the key simply is
    // not installed on this machine.
    let keys = KeyringKeySource::new();
    if keys.get(key_services::OPENROUTER, &account).is_err() {
        eprintln!(
            "skipping live OpenRouter test: no key in the OS keychain for \
             service \"{}\", account \"{account}\" \
             (install it, then run: cargo test -p chepi-provider --test live_openrouter -- --ignored)",
            key_services::OPENROUTER
        );
        return;
    }

    let connection = ProviderConnection {
        id: ConnectionId::new("openrouter"),
        kind: ConnectionKind::OpenRouter,
        label: "OpenRouter".to_string(),
        account: account.clone(),
    };
    let seam = ProviderModels::new(Arc::new(keys))
        .with_connection(connection)
        .seam();

    let bot = Bot {
        id: BotId::new("live"),
        name: "Echo".to_string(),
        color: "#7c5cff".to_string(),
        instructions: "You answer in a few words.".to_string(),
        enabled: true,
        brain: Some(Brain {
            connection: ConnectionId::new("openrouter"),
            // A cheap, fast default model on OpenRouter.
            model: "openai/gpt-oss-120b".to_string(),
            params: BrainParams::default(),
        }),
        runtime: RuntimeKind::Chepi,
        computer: None,
        tools: Vec::new(),
    };
    let (_, decisions_rx) = tokio::sync::mpsc::unbounded_channel();
    let deps = RuntimeDeps::new(
        Arc::new(FakeComputer::new()) as Arc<dyn Computer>,
        Arc::new(tokio::sync::Mutex::new(decisions_rx)),
        seam,
    );
    let runtime = StrandsRuntime::new(bot, deps);
    let work = Work {
        id: WorkId::new("live-1"),
        bot: BotId::new("live"),
        status: WorkStatus::Running,
    };

    // Two turns, each with a non-empty real reply.
    let first = runtime.execute(&work, "Say the word: ping.").await.unwrap();
    assert!(!first.trim().is_empty(), "turn 1 reply was empty");
    let second = runtime
        .execute(&work, "And now the word: pong.")
        .await
        .unwrap();
    assert!(!second.trim().is_empty(), "turn 2 reply was empty");
    println!("turn 1: {first}\nturn 2: {second}");
}
