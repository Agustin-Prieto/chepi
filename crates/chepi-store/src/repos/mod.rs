//! Repositories over the eleven tables of design §7. Methods live on
//! `Store`, grouped by table. Repos accept and return chepi-core domain
//! types where they exist (Bot, Caterva, ProviderConnection, Work,
//! ChatSession, Routine, Question); `usage` and `audit_log` are plain
//! records here — the daemon maps them to API JSON later.

pub mod audit;
pub mod bots;
pub mod bus;
pub mod catervas;
pub mod chats;
pub mod connections;
pub mod messages;
pub mod questions;
pub mod routines;
pub mod runs;
pub mod sessions;
pub mod usage;
pub mod works;

pub use audit::AuditRecord;
pub use bus::{BusDeliveryError, BusEntry};
pub use messages::{MessageOrigin, MessageRecord, MessageRole};
pub use questions::QuestionRecord;
pub use runs::{RunListing, RunRecord};
pub use usage::UsageEntry;
pub use works::{StartWorkError, WorkRecord};
