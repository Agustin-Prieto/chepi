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
                message: format!(
                    "computer paths are relative to {}: {path}",
                    self.root.display()
                ),
            });
        }
        // Validate the RELATIVE input: every component must be Normal —
        // no `..`, no `.` tricks. (Checking the joined path would be
        // wrong: the absolute root itself contributes a RootDir
        // component.) Then join onto the root.
        for component in Path::new(path).components() {
            use std::path::Component;
            match component {
                Component::Normal(_) => {}
                other => {
                    return Err(ComputerError {
                        message: format!(
                            "invalid computer path component in \"{path}\": {other:?}"
                        ),
                    });
                }
            }
        }
        Ok(self.root.join(path))
    }
}

impl Computer for LocalComputer {
    fn exec(&self, command: &[String]) -> Result<ExecOutcome, ComputerError> {
        let (program, args) = command.split_first().ok_or_else(|| ComputerError {
            message: "empty command".to_string(),
        })?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    /// A unique scratch root under the system temp dir, removed at the
    /// end of the test.
    fn temp_root() -> PathBuf {
        let n = TMP_SEQ.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("chepi-local-computer-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn nested_relative_paths_round_trip_through_the_root() {
        let root = temp_root();
        let computer = LocalComputer::new(&root);
        computer
            .write_file("nested/dir/file.txt", "hello")
            .unwrap_or_else(|error| panic!("write_file failed: {}", error.message));
        assert_eq!(
            computer
                .read_file("nested/dir/file.txt")
                .unwrap_or_else(|error| panic!("read_file failed: {}", error.message)),
            "hello"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("nested/dir/file.txt")).unwrap(),
            "hello"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parent_components_and_absolute_paths_are_rejected() {
        let root = temp_root();
        let computer = LocalComputer::new(&root);
        let escape = computer.write_file("../escape.txt", "no");
        assert!(escape.is_err(), "a `..` component must be rejected");
        assert!(
            !root.parent().unwrap().join("escape.txt").exists(),
            "the rejected write must not have landed outside the root"
        );
        assert!(
            computer.read_file("/etc/hostname").is_err(),
            "an absolute path must be rejected"
        );
        let _ = std::fs::remove_dir_all(&root);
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
        Err(ComputerError {
            message: self.reason.clone(),
        })
    }

    fn read_file(&self, _path: &str) -> Result<String, ComputerError> {
        Err(ComputerError {
            message: self.reason.clone(),
        })
    }

    fn write_file(&self, _path: &str, _contents: &str) -> Result<(), ComputerError> {
        Err(ComputerError {
            message: self.reason.clone(),
        })
    }
}
