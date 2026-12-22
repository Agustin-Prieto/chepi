//! The chepi runtime: bindings over [strands] (design §6). Strands owns the
//! agent loop; every module here maps one piece of chepi's domain onto it:
//!
//! - `engine`: `Bot` → `strands::Agent` (persona prompt, enabled tools,
//!   model seam, permission gate, audit hook).
//! - `tools`: chepi tools (fs read/write/list, exec) bound to the
//!   `Computer` port — they never touch the host directly.
//! - `permissions`: `auto|ask|deny` → an intervention handler; `ask`
//!   enqueues a chepi Question and suspends until the Decision arrives.
//! - `audit`: a strands hook that records every tool execution as a
//!   `chepi_core::domain::AuditEntry` through an injected sink.
//! - `stream`: strands `AgentStreamEvent` → `chepi_port::RuntimeEvent`.
//! - `session`: the session seam — a strands `Storage` over an in-memory
//!   map (the test backend; the daemon runs a chepi-store-backed one), with
//!   a `SessionManager` helper and the compaction-capable agent builder.
//!
//! This crate deliberately does **not** implement `chepi_port::AgentRuntime`:
//! that port is sync, while this loop is async (it polls a stream and
//! suspends on permission questions), and a sync `execute` would either
//! block the daemon's async callers or spawn its own reactor per call.
//! `StrandsRuntime::execute` (async, per bot) is the runtime entry point;
//! the port can grow an async shape when the daemon lands.

pub mod audit;
pub mod engine;
pub mod permissions;
pub mod session;
pub mod store_storage;
pub mod stream;
pub mod tools;

use std::sync::Arc;

use chepi_core::domain::{Bot, Decision, Question};

pub use engine::{RuntimeDeps, SessionPersistence, StrandsRuntime, build_agent};

/// Where progress events go (a `Vec` in tests, a channel in the daemon).
pub type EventSink = Arc<dyn Fn(chepi_port::events::RuntimeEvent) + Send + Sync>;
/// Where permission questions go, for the human to answer.
pub type QuestionSink = Arc<dyn Fn(Question) + Send + Sync>;
/// Where audit entries go.
pub type AuditSink = Arc<dyn Fn(chepi_core::domain::AuditEntry) + Send + Sync>;

/// A bot-to-bot bus message a run asks to deliver (design §5, v2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusRequest {
    /// The target bot's id.
    pub to: String,
    /// The message text.
    pub text: String,
}

/// The bus handler's acknowledgement of one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusAck {
    /// Whether the message was delivered (the target's work started).
    pub delivered: bool,
    /// The detail the tool returns to the model (the delivered string).
    pub detail: String,
}

/// Where bus messages go: the daemon's bus handler; tests inject fakes.
pub type BusSink = Arc<dyn Fn(BusRequest) -> Result<BusAck, String> + Send + Sync>;

/// The other end of the questions: the human's decisions, in order.
pub type DecisionSource = Arc<tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<Decision>>>;
/// The clock for audit timestamps (the core has none; the caller passes one).
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;
/// The model seam: tests inject a [`strands::testing::MockModel`] factory,
/// the provider step injects real Models (design §6, provider.rs).
pub type ModelSeam =
    Arc<dyn Fn(&Bot) -> strands::Result<Arc<dyn strands::models::Model>> + Send + Sync>;
