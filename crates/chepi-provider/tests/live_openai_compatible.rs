//! The first real conversation (S1, T6) against any OpenAI-compatible
//! endpoint — by default Nan (`https://api.nan.builders/v1`) through a
//! `FileKeySource` key, since the devbox runs no secret service.
//!
//! Env knobs:
//! - `CHEPI_LIVE_BASE_URL` (default `https://api.nan.builders/v1`)
//! - `CHEPI_LIVE_MODEL` (default `glm5.3-flash`)
//! - `CHEPI_LIVE_ACCOUNT` (default `default`; the key file lives at
//!   `~/.local/state/chepi/keys/openai-compatible/<account>`, mode 0600)
//!
//! Run:
//!
//! ```text
//! cargo test -p chepi-provider --test live_openai_compatible -- --ignored --nocapture
//! ```
//!
//! Two turns through `StrandsRuntime`, asserting non-empty real replies.
//! Each `execute` builds a fresh agent: the turns prove real replies, not
//! shared context — conversation memory across runs lands with the session
//! seam (chepi-store, a later build step).

use std::path::PathBuf;
use std::sync::Arc;

use chepi_core::domain::{
    Bot, Brain, BrainParams, ConnectionKind, ProviderConnection, RuntimeKind, Work, WorkStatus,
};
use chepi_core::ids::{BotId, ConnectionId, WorkId};
use chepi_port::computer::Computer;
use chepi_port::fakes::FakeComputer;
use chepi_port::keys::{FileKeySource, KeySource};
use chepi_provider::provider::{ProviderModels, key_services};
use chepi_runtime::{RuntimeDeps, StrandsRuntime};

#[ignore = "needs a real key file at ~/.local/state/chepi/keys/openai-compatible/<account> (0600)"]
#[tokio::test]
async fn an_openai_compatible_endpoint_holds_a_two_turn_conversation() {
    let base_url = std::env::var("CHEPI_LIVE_BASE_URL")
        .unwrap_or_else(|_| "https://api.nan.builders/v1".into());
    let model = std::env::var("CHEPI_LIVE_MODEL").unwrap_or_else(|_| "glm5.3-flash".into());
    let account = std::env::var("CHEPI_LIVE_ACCOUNT").unwrap_or_else(|_| "default".into());

    // Skip clearly when there is no key file: not a failure, the key simply
    // is not installed on this machine.
    let keys = FileKeySource::new(
        PathBuf::from(std::env::var("HOME").expect("HOME")).join(".local/state/chepi/keys"),
    );
    if keys.get(key_services::OPENAI_COMPATIBLE, &account).is_err() {
        eprintln!(
            "skipping live test: no key for service \"{}\", account \"{account}\" \
             (write it to ~/.local/state/chepi/keys/openai-compatible/{account}, mode 0600, \
             then run: cargo test -p chepi-provider --test live_openai_compatible -- --ignored)",
            key_services::OPENAI_COMPATIBLE
        );
        return;
    }

    let connection = ProviderConnection {
        id: ConnectionId::new("live"),
        kind: ConnectionKind::OpenAiCompatible {
            base_url: base_url.clone(),
        },
        label: "Live endpoint".to_string(),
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
            connection: ConnectionId::new("live"),
            model,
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
