//! Ports (traits) for every external dependency of the core, plus fakes for
//! tests. The core knows nothing about HTTP, LLMs or SSH: every external
//! dependency enters through a port implemented in an adapter crate.

pub mod computer;
pub mod events;
pub mod fakes;
pub mod ingress;
pub mod keys;
pub mod provider;
pub mod runtime;
pub mod tools;
