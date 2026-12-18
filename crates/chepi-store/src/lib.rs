//! chepi-store: SQLite persistence (design §7). A WAL database with
//! versioned migrations, repositories over chepi-core domain types, and
//! JSONL work transcripts under the state dir. Credentials never enter
//! this crate: connections carry only where a credential lives (§8).

pub mod error;
pub mod migrate;
pub mod repos;
pub mod store;
pub mod transcript;

pub use error::StoreError;
pub use store::{Store, StoreConfig};
pub use transcript::Transcripts;
