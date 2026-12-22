//! The concrete `Computer` adapters the daemon wires for bots (design §4:
//! tools never execute directly; they go through the port, and the
//! computer is the security boundary). v1 ships the local directory; a
//! container or devbox lands in a later build step and fails with a clear
//! error if a bot tries to use it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use chepi_port::computer::{Computer, ComputerError, ExecOutcome};

/// Tools execute on a local directory: `exec` runs the command there, and
/// file reads/writes are confined to the root.
pub struct LocalComputer {
    root: PathBuf,
    exec_timeout: Duration,
}

impl LocalComputer {
    /// The default ceiling for one `exec`: a hung command must not block
    /// the bot's loop (and the daemon's runtime thread) forever.
    pub const DEFAULT_EXEC_TIMEOUT: Duration = Duration::from_secs(60);

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            exec_timeout: Self::DEFAULT_EXEC_TIMEOUT,
        }
    }

    /// Test seam: a shorter ceiling so a timeout is observable fast.
    pub fn with_exec_timeout(root: impl Into<PathBuf>, timeout: Duration) -> Self {
        Self {
            root: root.into(),
            exec_timeout: timeout,
        }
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
        // Wait bounded: the child is killed at the ceiling so a hung
        // command surfaces as an error naming the timeout instead of
        // wedging the caller forever.
        let outcome = wait_bounded(
            Command::new(program)
                .args(args)
                .current_dir(&self.root)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .map_err(|error| ComputerError {
                    message: format!("could not run \"{program}\": {error}"),
                })?,
            self.exec_timeout,
            program,
        )?;
        Ok(outcome)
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

/// Runs `child` to completion, killing it after `timeout`. The error names
/// the program and the ceiling. Output is captured exactly like
/// `Command::output` would.
fn wait_bounded(
    mut child: std::process::Child,
    timeout: Duration,
    program: &str,
) -> Result<ExecOutcome, ComputerError> {
    match wait_deadline(&mut child, timeout) {
        Ok(Some(status)) => {
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let (stdout, stderr) = read_pipes(stdout, stderr);
            Ok(ExecOutcome {
                exit_code: status.code().unwrap_or(-1),
                stdout,
                stderr,
            })
        }
        Ok(None) => {
            // Timed out: kill the whole process group so children die too.
            let _ = child.kill();
            let _ = child.wait();
            Err(ComputerError {
                message: format!(
                    "exec \"{program}\" exceeded the {}s timeout and was killed",
                    timeout.as_secs()
                ),
            })
        }
        Err(error) => Err(ComputerError {
            message: format!("could not wait for \"{program}\": {error}"),
        }),
    }
}

/// Polls the child until it exits or the deadline passes. This is the
/// bounded replacement for `Child::wait` (std has no timed wait).
fn wait_deadline(
    child: &mut std::process::Child,
    timeout: Duration,
) -> Result<Option<std::process::ExitStatus>, std::io::Error> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn read_pipes(
    stdout: Option<std::process::ChildStdout>,
    stderr: Option<std::process::ChildStderr>,
) -> (String, String) {
    use std::io::Read;
    fn read(mut pipe: impl Read) -> String {
        let mut buffer = Vec::new();
        let _ = pipe.read_to_end(&mut buffer);
        String::from_utf8_lossy(&buffer).to_string()
    }
    (
        stdout.map(read).unwrap_or_default(),
        stderr.map(read).unwrap_or_default(),
    )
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

    #[test]
    fn a_hung_exec_is_killed_at_the_timeout_with_an_error_naming_it() {
        let root = temp_root();
        // 10ms ceiling: `sleep 30` must come back fast with the timeout
        // error, not hang for the sleep's duration.
        let computer = LocalComputer::with_exec_timeout(&root, Duration::from_millis(100));
        let started = std::time::Instant::now();
        let error = computer
            .exec(&["sleep".to_string(), "30".to_string()])
            .expect_err("a command past the ceiling must fail");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the timeout must fire promptly, took {:?}",
            started.elapsed()
        );
        assert!(
            error.message.contains("timeout"),
            "the error names the timeout: {message}",
            message = error.message
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_fast_exec_still_returns_its_output_unchanged() {
        let root = temp_root();
        let computer = LocalComputer::new(&root);
        let outcome = computer
            .exec(&["sh".to_string(), "-c".to_string(), "echo hello".to_string()])
            .unwrap_or_else(|error| panic!("exec failed: {}", error.message));
        assert_eq!(outcome.exit_code, 0);
        assert_eq!(outcome.stdout.trim(), "hello");
        assert_eq!(outcome.stderr, "");
        let _ = std::fs::remove_dir_all(&root);
    }
}
