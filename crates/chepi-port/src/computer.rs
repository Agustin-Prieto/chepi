//! The `Computer` port: where tools execute.

/// The result of running a command on a computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Why a computer operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerError {
    pub message: String,
}

/// Where tools execute: a local directory, a container, or a remote devbox.
/// Tools never execute directly; they go through this port. The computer is
/// the real security boundary. The agent loop shares the computer across
/// tasks, so implementations must be `Send + Sync`.
pub trait Computer: Send + Sync {
    /// Run a command with its arguments.
    fn exec(&self, command: &[String]) -> Result<ExecOutcome, ComputerError>;
    /// Read a text file from the computer's workspace.
    fn read_file(&self, path: &str) -> Result<String, ComputerError>;
    /// Write a text file on the computer's workspace.
    fn write_file(&self, path: &str, contents: &str) -> Result<(), ComputerError>;
}
