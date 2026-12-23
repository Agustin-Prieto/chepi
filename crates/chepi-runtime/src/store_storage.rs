//! The chepi-store-backed strands `Storage` (v1.5 §6 session.rs): the
//! daemon wraps the store's `session_kv` table so conversation snapshots
//! survive restarts. The runtime only knows the `Arc<dyn Storage>` seam.

use std::sync::Arc;

use strands::storage::Storage;

/// The strands `Storage` trait object the daemon stores (package 3 S6):
/// the daemon names the seam, strands stays inside the runtime crate.
pub type SessionStorage = Arc<dyn Storage>;

use crate::Clock;
use chepi_store::Store;

/// A `Storage` over the store: keys are opaque strings, values raw bytes.
/// It persists — `is_ephemeral` is false — so a chat resumes across
/// daemon restarts.
#[derive(Clone)]
pub struct StoreStorage {
    store: Arc<Store>,
    now_secs: Clock,
}

impl StoreStorage {
    pub fn new(store: Arc<Store>, now_secs: Clock) -> Self {
        Self { store, now_secs }
    }
}

/// Keys are opaque but not lawless: empty, backslashes and `..` segments
/// stay out, as in the shipped backends and the runtime's test backend.
fn validate_key(key: &str) -> strands::Result<()> {
    if key.is_empty() || key.contains('\\') || key.split('/').any(|segment| segment == "..") {
        return Err(strands::StorageError::new(format!("invalid storage key: {key}")).into());
    }
    Ok(())
}

#[strands::async_trait]
impl Storage for StoreStorage {
    async fn write(&self, key: &str, data: &[u8]) -> strands::Result<()> {
        validate_key(key)?;
        self.store
            .kv_put(key, data, (self.now_secs)())
            .map_err(|error| strands::StorageError::new(error.message))?;
        Ok(())
    }

    async fn read(&self, key: &str) -> strands::Result<Option<Vec<u8>>> {
        validate_key(key)?;
        match self.store.kv_get(key) {
            Ok(value) => Ok(value),
            Err(error) => Err(strands::StorageError::new(error.message).into()),
        }
    }

    async fn delete(&self, key: &str) -> strands::Result<()> {
        validate_key(key)?;
        self.store
            .kv_delete(key)
            .map_err(|error| strands::StorageError::new(error.message))?;
        Ok(())
    }

    async fn list(&self, prefix: &str) -> strands::Result<Vec<String>> {
        // The store lists ascending, as the trait requires.
        self.store
            .kv_list(prefix)
            .map_err(|error| strands::StorageError::new(error.message).into())
    }

    fn storage_type(&self) -> &str {
        "StoreStorage"
    }

    fn is_ephemeral(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use chepi_store::StoreConfig;

    use super::*;

    fn scratch_store() -> (Arc<Store>, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "chepi-daemon-storage-test-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos(),
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        (
            Arc::new(
                Store::open(StoreConfig {
                    db_path: dir.join("chepi.db"),
                    state_dir: dir.clone(),
                })
                .unwrap(),
            ),
            dir,
        )
    }

    #[tokio::test]
    async fn store_storage_round_trips_and_persists() {
        let (store, dir) = scratch_store();
        let storage = StoreStorage::new(store, Arc::new(|| 42));
        assert!(!Storage::is_ephemeral(&storage));
        assert_eq!(Storage::storage_type(&storage), "StoreStorage");

        storage
            .write("session/s1/snapshots/latest", b"data")
            .await
            .unwrap();
        assert_eq!(
            storage.read("session/s1/snapshots/latest").await.unwrap(),
            Some(b"data".to_vec())
        );
        storage.write("session/s0/x", b"earlier").await.unwrap();
        assert_eq!(
            storage.list("session/s").await.unwrap(),
            vec![
                "session/s0/x".to_string(),
                "session/s1/snapshots/latest".to_string()
            ]
        );

        // It survives a reopen (the same database, a new store).
        let reopened = StoreStorage::new(
            Arc::new(
                Store::open(StoreConfig {
                    db_path: dir.join("chepi.db"),
                    state_dir: dir.clone(),
                })
                .unwrap(),
            ),
            Arc::new(|| 43),
        );
        assert_eq!(
            reopened.read("session/s1/snapshots/latest").await.unwrap(),
            Some(b"data".to_vec())
        );

        storage.delete("session/s1/snapshots/latest").await.unwrap();
        assert_eq!(
            storage.read("session/s1/snapshots/latest").await.unwrap(),
            None
        );

        // Invalid keys are rejected, as in the shipped backends.
        assert!(storage.write("", b"x").await.is_err());
        assert!(storage.write("a\\b", b"x").await.is_err());
        assert!(storage.write("a/../b", b"x").await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
