//! Shared test helpers for the chepi workspace (package 4 S6): a
//! self-cleaning scratch directory and an async poll-until. Previously
//! duplicated across the daemon, store, runtime and provider suites.
//!
//! Each test binary depends on this crate as a dev-dependency; nothing
//! outside `[dev-dependencies]` may use it.

use std::path::PathBuf;
use std::time::Duration;

/// A unique directory under the system temp dir, removed (with everything
/// under it) when the value drops.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "chepi-test-{}-{unique}-{}",
            std::process::id(),
            label()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Default for Scratch {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Distinguishes scratch dirs of different test binaries colliding in the
/// same temp dir with the same nanosecond timestamp.
fn label() -> String {
    std::env::args()
        .next()
        .map(|arg| {
            std::path::Path::new(&arg)
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_else(|| "test".to_string())
        })
        .unwrap_or_else(|| "test".to_string())
}

/// Polls every millisecond until `condition` holds, panicking after
/// `iters` attempts. Spawned run tasks only make progress while the
/// test task awaits, so this is how tests observe asynchronous effects.
pub async fn wait_until(condition: impl Fn() -> bool) {
    for _ in 0..5000 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("condition never became true");
}
