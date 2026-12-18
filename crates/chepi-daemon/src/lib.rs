//! chepi-daemon: the axum REST + SSE API (design §9), the static SPA at
//! `/`, and the wiring that binds the store, the runtime and the provider
//! seam behind their ports. The binary is in `main.rs`; tests inject
//! fakes through [`state::DaemonState::builder`].

pub mod auth;
pub mod bus;
pub mod chat;
pub mod computer;
pub mod config;
pub mod dto;
pub mod error;
pub mod hub;
pub mod routes;
pub mod scheduler;
pub mod state;
pub mod storage;
pub mod sweep;

pub use chepi_runtime::ModelSeam;
pub use error::ApiError;
pub use hub::Hub;
pub use routes::router;
pub use state::{ConnectionTestOutcome, DaemonState};
