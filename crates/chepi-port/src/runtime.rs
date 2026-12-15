//! The `AgentRuntime` port: who runs the agent loop.

use chepi_core::domain::Work;

/// Why an agent run failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeError {
    pub message: String,
}

/// Who runs the agent loop. Default: chepi's own harness (`chepi-runtime`);
/// others (gentle relay, opencode, claude, codex) are connections implemented
/// in adapter crates.
pub trait AgentRuntime {
    /// Execute one agent run for `work` with the given prompt, returning the
    /// final result text. Progress events feed the timeline and SSE.
    fn execute(&self, work: &Work, prompt: &str) -> Result<String, RuntimeError>;
}
