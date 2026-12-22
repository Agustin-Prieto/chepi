//! The `KeySource` port: where provider credentials come from (design §8).
//!
//! Credentials live in the OS keychain, with a `0600`-file fallback for
//! machines without a secret service. A key is only ever the result of a
//! [`KeySource::get`] call: no chepi type stores it, no `Debug` output
//! carries it, and nothing logs it.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// Why reading or storing a credential failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyError {
    pub message: String,
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Reads and stores provider credentials (design §8): the OS keychain with
/// a `0600`-file fallback. The key is only ever a call result; a `Debug`
/// output of an implementation must never carry it.
pub trait KeySource: Send + Sync {
    /// Reads the credential stored for `service`/`account`.
    fn get(&self, service: &str, account: &str) -> Result<String, KeyError>;
    /// Stores or replaces the credential for `service`/`account`.
    fn set(&self, service: &str, account: &str, key: &str) -> Result<(), KeyError>;
}

/// The OS keychain through the `keyring` crate. On a machine without a
/// secret service the call fails with a typed [`KeyError`] at runtime —
/// that is the signal to fall back to a [`FileKeySource`].
#[derive(Debug, Default)]
pub struct KeyringKeySource;

impl KeyringKeySource {
    pub fn new() -> Self {
        Self
    }
}

impl KeySource for KeyringKeySource {
    fn get(&self, service: &str, account: &str) -> Result<String, KeyError> {
        let entry = keyring_entry(service, account)?;
        entry
            .get_password()
            .map_err(|error| typed(service, account, format!("keychain read failed: {error}")))
    }

    fn set(&self, service: &str, account: &str, key: &str) -> Result<(), KeyError> {
        let entry = keyring_entry(service, account)?;
        entry
            .set_password(key)
            .map_err(|error| typed(service, account, format!("keychain write failed: {error}")))
    }
}

fn keyring_entry(service: &str, account: &str) -> Result<keyring::Entry, KeyError> {
    keyring::Entry::new(service, account)
        .map_err(|error| typed(service, account, format!("keychain unavailable: {error}")))
}

fn typed(service: &str, account: &str, cause: String) -> KeyError {
    KeyError {
        message: format!("key error for \"{service}\"/\"{account}\": {cause}"),
    }
}

/// The file fallback under `root`: `<root>/<service>/<account>`, created
/// `0600` when a key is stored; a group- or world-readable key file is
/// refused on read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileKeySource {
    root: PathBuf,
}

impl FileKeySource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, service: &str, account: &str) -> Result<PathBuf, KeyError> {
        for part in [service, account] {
            if !valid_component(part) {
                return Err(KeyError {
                    message: format!("invalid key source name: \"{part}\""),
                });
            }
        }
        Ok(self.root.join(service).join(account))
    }
}

/// Names stay inside `<root>/<service>/<account>`: no separators, no `..`,
/// no control characters.
fn valid_component(part: &str) -> bool {
    !part.is_empty()
        && !part.contains('/')
        && !part.contains('\\')
        && part != "."
        && part != ".."
        && !part.chars().any(char::is_control)
}

impl KeySource for FileKeySource {
    fn get(&self, service: &str, account: &str) -> Result<String, KeyError> {
        let path = self.path(service, account)?;
        let contents = fs::read_to_string(&path).map_err(|error| {
            typed(
                service,
                account,
                format!("no key file at {}: {error}", path.display()),
            )
        })?;
        refuse_readable(&path, service, account)?;
        // The file stores the key with one trailing newline; the key itself
        // never carries it.
        Ok(contents.trim_end_matches(['\n', '\r']).to_string())
    }

    fn set(&self, service: &str, account: &str, key: &str) -> Result<(), KeyError> {
        let path = self.path(service, account)?;
        let dir = path.parent().unwrap_or(&self.root);
        fs::create_dir_all(dir).map_err(|error| {
            typed(
                service,
                account,
                format!("could not create key dir: {error}"),
            )
        })?;
        // Create the file owner-only from the start: no world-readable
        // window on disk, even if the process dies between creation and the
        // first write.
        write_private(&path, format!("{key}\n"), service, account)?;
        Ok(())
    }
}

/// Writes `contents` to `path` with owner-only permissions from creation.
#[cfg(unix)]
fn write_private(
    path: &Path,
    contents: String,
    service: &str,
    account: &str,
) -> Result<(), KeyError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .mode(0o600)
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)
        .map_err(|error| {
            typed(
                service,
                account,
                format!("could not create key file: {error}"),
            )
        })?;
    file.write_all(contents.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|error| {
            typed(
                service,
                account,
                format!("could not write key file: {error}"),
            )
        })?;
    Ok(())
}

/// Non-Unix fallback: no mode bit to set at creation.
#[cfg(not(unix))]
fn write_private(
    path: &Path,
    contents: String,
    service: &str,
    account: &str,
) -> Result<(), KeyError> {
    fs::write(path, contents).map_err(|error| {
        typed(
            service,
            account,
            format!("could not write key file: {error}"),
        )
    })
}

/// Refuses a group- or world-readable key file.
#[cfg(unix)]
fn refuse_readable(path: &Path, service: &str, account: &str) -> Result<(), KeyError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)
        .map_err(|error| {
            typed(
                service,
                account,
                format!("could not stat key file: {error}"),
            )
        })?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(typed(
            service,
            account,
            "key file is group or world readable; chmod 600 it".to_string(),
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn refuse_readable(path: &Path, service: &str, account: &str) -> Result<(), KeyError> {
    let _ = (path, service, account);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh scratch directory under the system temp dir; the test
    /// removes it on teardown.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.subsec_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir()
                .join(format!("chepi-keys-test-{unique}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    fn file_mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn file_source_round_trips_with_0600_permissions() {
        let scratch = Scratch::new();
        let source = FileKeySource::new(scratch.0.clone());
        source.set("openrouter", "default", "sk-or-test").unwrap();

        assert_eq!(source.get("openrouter", "default").unwrap(), "sk-or-test");
        #[cfg(unix)]
        assert_eq!(
            file_mode(&scratch.0.join("openrouter").join("default")),
            0o600
        );
    }

    /// The file must never exist world-readable, not even briefly: the mode
    /// is owner-only at creation, so an overwriting `set` of an existing
    /// 0600 file keeps 0600, and a fresh file is born 0600.
    #[cfg(unix)]
    #[test]
    fn set_never_leaves_a_world_readable_file_even_on_overwrite() {
        let scratch = Scratch::new();
        let source = FileKeySource::new(scratch.0.clone());
        source.set("openrouter", "default", "sk-or-test").unwrap();
        // Overwrite through the public API: mode must stay 0600.
        source
            .set("openrouter", "default", "sk-or-rotated")
            .unwrap();
        assert_eq!(
            file_mode(&scratch.0.join("openrouter").join("default")),
            0o600
        );
        assert_eq!(
            source.get("openrouter", "default").unwrap(),
            "sk-or-rotated"
        );
    }

    #[cfg(unix)]
    #[test]
    fn file_source_refuses_a_world_readable_key_file() {
        let scratch = Scratch::new();
        let dir = scratch.0.join("openrouter");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("default");
        fs::write(&path, "sk-or-test\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        let error = FileKeySource::new(scratch.0.clone())
            .get("openrouter", "default")
            .unwrap_err();
        assert!(error.message.contains("readable"), "{}", error.message);
    }

    #[test]
    fn file_source_reports_a_clear_error_for_a_missing_key() {
        let scratch = Scratch::new();
        let error = FileKeySource::new(scratch.0.clone())
            .get("openrouter", "nobody")
            .unwrap_err();
        assert!(error.message.contains("no key file"), "{}", error.message);
    }

    #[test]
    fn file_source_rejects_names_that_leave_the_root() {
        let source = FileKeySource::new("/tmp/chepi-never-touched");
        for (service, account) in [("../escape", "default"), ("openrouter", "a/b"), ("", "x")] {
            let error = source.get(service, account).unwrap_err();
            assert!(error.message.contains("invalid key source name"));
        }
    }

    #[test]
    fn the_keyring_source_reports_a_clear_error_without_a_backend() {
        // Does not require a real keychain: on this machine there may be
        // none, and the only assertion is that a failure is a typed
        // [`KeyError`] naming the service, never a panic and never the key.
        let result = KeyringKeySource::new().get("chepi-port-test", "no-such-account");
        if let Err(error) = result {
            assert!(
                error.message.contains("chepi-port-test"),
                "{}",
                error.message
            );
        }
    }

    #[test]
    fn debug_output_never_carries_a_key() {
        let scratch = Scratch::new();
        let source = FileKeySource::new(scratch.0.clone());
        source
            .set("openrouter", "default", "sk-or-very-secret")
            .unwrap();
        assert!(!format!("{source:?}").contains("sk-or-very-secret"));
        assert!(!format!("{:?}", KeyringKeySource).contains("sk-or-very-secret"));
    }
}
