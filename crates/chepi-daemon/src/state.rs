//! The daemon state: everything the API handlers and chat runs share.
//! Hexagonal wiring — the binary builds concrete adapters (store, provider
//! models over key sources, local computers) behind the ports; tests inject
//! fakes through the same fields via [`DaemonState::builder`].

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chepi_core::domain::{Bot, Brain, ComputerSpec, Decision, ProviderConnection};
use chepi_core::ids::{ConnectionId, WorkId};
use chepi_port::computer::Computer;
use chepi_port::keys::{FileKeySource, KeySource, KeyringKeySource};
use chepi_provider::provider::{ProviderModels, build_model};
use chepi_runtime::{Clock, ModelSeam};
use chepi_store::Store;
use tokio::sync::mpsc::UnboundedSender;

use crate::computer::{LocalComputer, NullComputer};
use crate::hub::Hub;

/// The computer a run's tools execute on, chosen per bot.
pub type ComputerFactory = Arc<dyn Fn(&Bot) -> Result<Arc<dyn Computer>, String> + Send + Sync>;

/// The outcome of `POST /api/connections/:id/test`: `ok`/`error` only —
/// never key material, never a credential fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionTestOutcome {
    pub ok: bool,
    pub provider: Option<String>,
    pub error: Option<String>,
}

/// Builds a model on `connection` and pings it (a one-token request or an
/// equivalent cheap check). `model` overrides the model id when given.
pub type ConnectionTest = Arc<
    dyn Fn(&str, Option<String>) -> futures::future::BoxFuture<'static, ConnectionTestOutcome>
        + Send
        + Sync,
>;

/// A question still waiting for the human, with the channel that resumes
/// its paused loop.
pub struct PendingDecision {
    pub work: WorkId,
    pub sender: UnboundedSender<Decision>,
}

/// The shared daemon state.
pub struct DaemonState {
    pub store: Arc<Store>,
    /// The session snapshots' backend (v1.5 §6): a strands `Storage` over
    /// the store, so conversations survive restarts.
    pub storage: Arc<dyn strands::storage::Storage>,
    pub token: String,
    pub hub: Hub,
    /// Where provider credentials come from (design §8).
    pub keys: Arc<dyn KeySource>,
    /// The runtime's model seam: the bot's brain as a strands Model.
    pub models: ModelSeam,
    /// Where each bot's tools execute.
    pub computers: ComputerFactory,
    /// The connection tester behind `POST /api/connections/:id/test`.
    pub connection_test: ConnectionTest,
    /// Open questions → the channel that resumes their loop.
    pub decisions: std::sync::Mutex<HashMap<String, PendingDecision>>,
    /// The clock (the core has none; tests pin it).
    pub clock: Clock,
    works_started: AtomicU64,
    questions_created: AtomicU64,
    routines_created: AtomicU64,
    bus_threads_started: AtomicU64,
}

pub struct DaemonStateBuilder {
    store: Arc<Store>,
    token: String,
    keys: Option<Arc<dyn KeySource>>,
    models: Option<ModelSeam>,
    computers: Option<ComputerFactory>,
    connection_test: Option<ConnectionTest>,
    clock: Option<Clock>,
}

impl DaemonState {
    /// Builds a state with fakes overridable one by one. The token is
    /// required here too: an empty token locks every request out rather
    /// than opening the API.
    pub fn builder(store: Arc<Store>, token: impl Into<String>) -> DaemonStateBuilder {
        DaemonStateBuilder {
            store,
            token: token.into(),
            keys: None,
            models: None,
            computers: None,
            connection_test: None,
            clock: None,
        }
    }

    /// The binary's wiring: keychain keys with a 0600 file fallback under
    /// the state dir (§8), provider models over them, local computers, a
    /// real connection ping, and the system clock.
    pub fn production(store: Arc<Store>, token: String) -> Self {
        let keys: Arc<dyn KeySource> = Arc::new(FallbackKeySource::new(
            KeyringKeySource::new(),
            FileKeySource::new(store.config().state_dir.join("keys")),
        ));
        let models = production_models(Arc::clone(&store), Arc::clone(&keys));
        let tester = production_connection_test(Arc::clone(&store), Arc::clone(&keys));
        Self::builder(store, token)
            .keys(keys)
            .models(models)
            .computers(production_computers())
            .connection_test(tester)
            .build()
    }

    /// The next transcript-safe work id: `w-<unix secs>-<counter>`.
    pub fn next_work_id(&self) -> WorkId {
        let n = self.works_started.fetch_add(1, Ordering::SeqCst) + 1;
        WorkId::new(format!("w-{}-{n}", (self.clock)()))
    }

    /// The next unique question id: `q-<unix secs>-<counter>`. The unix
    /// seconds keep ids unique across daemon restarts over the persisted
    /// questions table, the same restart safety work ids have.
    pub fn next_question_id(&self) -> String {
        let n = self.questions_created.fetch_add(1, Ordering::SeqCst) + 1;
        format!("q-{}-{n}", (self.clock)())
    }

    /// The next unique routine id: `r-<unix secs>-<counter>`, the same
    /// restart safety work and question ids have.
    pub fn next_routine_id(&self) -> String {
        let n = self.routines_created.fetch_add(1, Ordering::SeqCst) + 1;
        format!("r-{}-{n}", (self.clock)())
    }

    /// The next bus thread id: `t-<unix secs>-<counter>` — the same
    /// restart-safe shape the work, question and routine ids use.
    pub fn next_bus_thread_id(&self) -> String {
        let n = self.bus_threads_started.fetch_add(1, Ordering::SeqCst) + 1;
        format!("t-{}-{n}", (self.clock)())
    }
}

impl DaemonStateBuilder {
    pub fn keys(mut self, keys: Arc<dyn KeySource>) -> Self {
        self.keys = Some(keys);
        self
    }

    pub fn models(mut self, models: ModelSeam) -> Self {
        self.models = Some(models);
        self
    }

    pub fn computers(mut self, computers: ComputerFactory) -> Self {
        self.computers = Some(computers);
        self
    }

    pub fn connection_test(mut self, tester: ConnectionTest) -> Self {
        self.connection_test = Some(tester);
        self
    }

    pub fn clock(mut self, clock: Clock) -> Self {
        self.clock = Some(clock);
        self
    }

    pub fn build(self) -> DaemonState {
        let keys = self.keys.unwrap_or_else(|| {
            Arc::new(FallbackKeySource::new(
                KeyringKeySource::new(),
                FileKeySource::new(self.store.config().state_dir.join("keys")),
            )) as Arc<dyn KeySource>
        });
        let clock = self.clock.unwrap_or_else(default_clock);
        let store = self.store;
        DaemonState {
            models: self
                .models
                .unwrap_or_else(|| production_models(Arc::clone(&store), Arc::clone(&keys))),
            computers: self.computers.unwrap_or_else(production_computers),
            connection_test: self.connection_test.unwrap_or_else(|| {
                production_connection_test(Arc::clone(&store), Arc::clone(&keys))
            }),
            clock: Arc::clone(&clock),
            store: Arc::clone(&store),
            storage: Arc::new(crate::storage::StoreStorage::new(store, clock)),
            token: self.token,
            hub: Hub::new(),
            keys,
            decisions: std::sync::Mutex::new(HashMap::new()),
            works_started: AtomicU64::new(0),
            questions_created: AtomicU64::new(0),
            routines_created: AtomicU64::new(0),
            bus_threads_started: AtomicU64::new(0),
        }
    }
}

fn default_clock() -> Clock {
    Arc::new(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_secs())
            .unwrap_or(0)
    })
}

/// The model seam over the store's connections: resolved at call time, so
/// connections created through the API are immediately usable.
fn production_models(store: Arc<Store>, keys: Arc<dyn KeySource>) -> ModelSeam {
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

/// The production computer factory: local directory adapters for `Local`
/// bots, clear refusals for specs without an adapter.
pub fn production_computers() -> ComputerFactory {
    Arc::new(|bot: &Bot| match &bot.computer {
        Some(ComputerSpec::Local { path }) => {
            Ok(Arc::new(LocalComputer::new(path.clone())) as Arc<dyn Computer>)
        }
        Some(ComputerSpec::Container { image }) => Err(format!(
            "computer \"container:{image}\" lands in a later build step"
        )),
        Some(ComputerSpec::Devbox { host }) => Err(format!(
            "computer \"devbox:{host}\" lands in a later build step"
        )),
        None => Ok(Arc::new(NullComputer::no_computer()) as Arc<dyn Computer>),
    })
}

/// The production tester: build the model from the stored connection and
/// the key source (validating the mapping and that the credential is
/// reachable), then send a one-token request through a bare strands agent.
/// Any failure — missing key, unmapped provider, network error — lands in
/// `error`, never key material.
fn production_connection_test(store: Arc<Store>, keys: Arc<dyn KeySource>) -> ConnectionTest {
    Arc::new(move |id: &str, model: Option<String>| {
        let store = Arc::clone(&store);
        let keys = Arc::clone(&keys);
        let id = id.to_string();
        Box::pin(async move {
            let connection = match store.get_connection(&ConnectionId::new(id.clone())) {
                Ok(Some(connection)) => connection,
                Ok(None) => {
                    return ConnectionTestOutcome {
                        ok: false,
                        provider: None,
                        error: Some(format!("no connection \"{id}\"")),
                    };
                }
                Err(error) => {
                    return ConnectionTestOutcome {
                        ok: false,
                        provider: None,
                        error: Some(error.to_string()),
                    };
                }
            };
            let provider = crate::dto::provider_name(&connection.kind);
            match ping(&connection, model, keys.as_ref()).await {
                Ok(()) => ConnectionTestOutcome {
                    ok: true,
                    provider: Some(provider),
                    error: None,
                },
                Err(error) => ConnectionTestOutcome {
                    ok: false,
                    provider: Some(provider),
                    error: Some(error),
                },
            }
        })
    })
}

async fn ping(
    connection: &ProviderConnection,
    model: Option<String>,
    keys: &dyn KeySource,
) -> Result<(), String> {
    if matches!(
        connection.kind,
        chepi_core::domain::ConnectionKind::Unmapped(_)
    ) {
        return Err("this provider has no adapter yet".to_string());
    }
    let brain = Brain {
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

/// The OS keychain first; on any failure the 0600 file store under the
/// state dir (design §8: keychain, fallback to file).
pub struct FallbackKeySource {
    primary: KeyringKeySource,
    fallback: FileKeySource,
}

impl FallbackKeySource {
    pub fn new(primary: KeyringKeySource, fallback: FileKeySource) -> Self {
        Self { primary, fallback }
    }
}

impl KeySource for FallbackKeySource {
    fn get(&self, service: &str, account: &str) -> Result<String, chepi_port::keys::KeyError> {
        match self.primary.get(service, account) {
            Ok(key) => Ok(key),
            Err(primary_error) => self
                .fallback
                .get(service, account)
                .map_err(|fallback_error| chepi_port::keys::KeyError {
                    message: format!("{primary_error}; file fallback: {fallback_error}"),
                }),
        }
    }

    fn set(
        &self,
        service: &str,
        account: &str,
        key: &str,
    ) -> Result<(), chepi_port::keys::KeyError> {
        if self.primary.set(service, account, key).is_ok() {
            return Ok(());
        }
        self.fallback.set(service, account, key)
    }
}
