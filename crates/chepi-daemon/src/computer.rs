//! The concrete `Computer` adapters the daemon wires for bots (design §4:
//! tools never execute directly; they go through the port, and the
//! computer is the security boundary). v1 ships the local directory; a
//! container or devbox lands in a later build step and fails with a clear
//! error if a bot tries to use it.

use std::path::{Path, PathBuf};
use std::process::Command;

use chepi_port::computer::{Computer, ComputerError, ExecOutcome};

/// Tools execute on a local directory: `exec` runs the command there, and
/// file reads/writes are confined to the root.
pub struct LocalComputer {
    root: PathBuf,
}

impl LocalComputer {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn resolve(&self, path: &str) -> Result<PathBuf, ComputerError> {
        if Path::new(path).is_absolute() {
            return Err(ComputerError {
                message: format!("computer paths are relative to {}: {path}", self.root.display()),
            });
        }
        let resolved = self.root.join(path);
        // Every component must stay inside the root: no `..`, no `.` tricks.
        for component in resolved.components() {
            use std::path::Component;
            match component {
                Component::Normal(_) => {}
                other => {
                    return Err(ComputerError {
                        message: format!("invalid computer path component in \"{path}\": {other:?}"),
                    });
                }
            }
        }
        Ok(resolved)
    }
}

impl Computer for LocalComputer {
    fn exec(&self, command: &[String]) -> Result<ExecOutcome, ComputerError> {
        let (program, args) = command
            .split_first()
            .ok_or_else(|| ComputerError { message: "empty command".to_string() })?;
        let output = Command::new(program)
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|error| ComputerError {
                message: format!("could not run \"{program}\": {error}"),
            })?;
        Ok(ExecOutcome {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        })
    }

    fn read_file(&self, path: &str) -> Result<String, ComputerError> {
        std::fs::read_to_string(self.resolve(path)?).map_err(|error| ComputerError {
            message: format!("could not read \"{path}\": {error}"),
        })
    }

    fn write_file(&self, path: &str, contents: &str) -> Result<(), ComputerError> {
        let resolved = self.resolve(path)?;
        if let Some(parent) = resolved.parent() {
            std::fs::create_dir_all(parent).map_err(|error| ComputerError {
                message: format!("could not create the directory of \"{path}\": {error}"),
            })?;
        }
        std::fs::write(&resolved, contents).map_err(|error| ComputerError {
            message: format!("could not write \"{path}\": {error}"),
        })
    }
}

/// A computer that refuses everything: for bots with no computer (they
/// only converse) and for specs no adapter covers yet.
pub struct NullComputer {
    reason: String,
}

impl NullComputer {
    pub fn no_computer() -> Self {
        Self {
            reason: "this bot has no computer; it cannot run tools".to_string(),
        }
    }

    pub fn later_step(label: &str) -> Self {
        Self {
            reason: format!("computer \"{label}\" lands in a later build step"),
        }
    }
}

impl Computer for NullComputer {
    fn exec(&self, _command: &[String]) -> Result<ExecOutcome, ComputerError> {
        Err(ComputerError { message: self.reason.clone() })
    }

    fn read_file(&self, _path: &str) -> Result<String, ComputerError> {
        Err(ComputerError { message: self.reason.clone() })
    }

    fn write_file(&self, _path: &str, _contents: &str) -> Result<(), ComputerError> {
        Err(ComputerError { message: self.reason.clone() })
    }
}
