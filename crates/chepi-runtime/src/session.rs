//! The session seam (design §6 session.rs): a chepi `Storage`
//! implementation of the strands storage trait over an in-memory map (the
//! test backend; the daemon runs a chepi-store-backed one) plus the
//! `SessionManager` helper the agent builder attaches.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use strands::storage::Storage;

/// An in-memory map backend: the shape chepi-store will replace.
#[derive(Debug, Default)]
pub struct MapStorage {
    map: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl MapStorage {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Vec<u8>>> {
        self.map.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Keys are opaque but not lawless: empty, backslashes and `..` segments
/// stay out, as in the shipped backends.
fn validate_key(key: &str) -> strands::Result<()> {
    if key.is_empty() || key.contains('\\') || key.split('/').any(|segment| segment == "..") {
        return Err(strands::StorageError::new(format!("invalid storage key: {key}")).into());
    }
    Ok(())
}

#[strands::async_trait]
impl Storage for MapStorage {
    async fn write(&self, key: &str, data: &[u8]) -> strands::Result<()> {
        validate_key(key)?;
        self.lock().insert(key.to_string(), data.to_vec());
        Ok(())
    }

    async fn read(&self, key: &str) -> strands::Result<Option<Vec<u8>>> {
        validate_key(key)?;
        Ok(self.lock().get(key).cloned())
    }

    async fn delete(&self, key: &str) -> strands::Result<()> {
        validate_key(key)?;
        self.lock().remove(key);
        Ok(())
    }

    async fn list(&self, prefix: &str) -> strands::Result<Vec<String>> {
        // BTreeMap iteration is sorted ascending, as the trait requires.
        Ok(self
            .lock()
            .range(prefix.to_string()..)
            .take_while(|(key, _)| key.starts_with(prefix))
            .map(|(key, _)| key.clone())
            .collect())
    }

    fn storage_type(&self) -> &str {
        "MapStorage"
    }

    fn is_ephemeral(&self) -> bool {
        true
    }
}

/// A `SessionManager` over our storage: what the agent attaches to save and
/// restore a session.
pub fn session_manager(
    storage: Arc<dyn Storage>,
    session_id: &str,
) -> strands::Result<strands::SessionManager> {
    strands::SessionManager::builder()
        .session_id(session_id)
        .storage(storage)
        .build()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use strands::Agent;
    use strands::storage::Storage;
    use strands::testing::MockModel;

    use super::*;

    #[tokio::test]
    async fn map_storage_round_trips_bytes() {
        let storage = MapStorage::new();
        storage.write("a/one", b"1").await.unwrap();
        storage.write("a/two", b"2").await.unwrap();
        storage.write("b/three", b"3").await.unwrap();

        assert_eq!(storage.read("a/one").await.unwrap(), Some(b"1".to_vec()));
        // The list is sorted ascending under its prefix.
        assert_eq!(
            storage.list("a/").await.unwrap(),
            vec!["a/one".to_string(), "a/two".to_string()]
        );
        assert_eq!(storage.list("").await.unwrap().len(), 3);

        storage.delete("a/one").await.unwrap();
        assert_eq!(storage.read("a/one").await.unwrap(), None);
        // Deleting a missing key is a no-op.
        storage.delete("a/one").await.unwrap();
    }

    #[tokio::test]
    async fn map_storage_rejects_invalid_keys() {
        let storage = MapStorage::new();
        assert!(storage.write("", b"x").await.is_err());
        assert!(storage.write("a\\b", b"x").await.is_err());
        assert!(storage.write("a/../b", b"x").await.is_err());
        assert!(storage.read("").await.is_err());
    }

    #[tokio::test]
    async fn map_storage_reports_its_type() {
        let storage = MapStorage::new();
        assert_eq!(Storage::storage_type(&storage), "MapStorage");
        assert!(Storage::is_ephemeral(&storage));
    }

    #[tokio::test]
    async fn the_conversation_resumes_across_two_agents() {
        let storage: Arc<dyn Storage> = Arc::new(MapStorage::new());

        // First agent: one turn lands in the session.
        let first_model = MockModel::new().with_turn("hi there");
        let first = Agent::builder()
            .model(first_model.clone())
            .session_manager(session_manager(Arc::clone(&storage), "s1").unwrap())
            .printer(false)
            .build()
            .unwrap();
        let mut first = first;
        first.invoke("hello").await.unwrap();
        assert_eq!(first_model.requests().len(), 1);

        // Second agent, same session: it starts from the saved history.
        let restored_model = MockModel::new().with_turn("and again");
        let mut restored = Agent::builder()
            .model(restored_model.clone())
            .session_manager(session_manager(storage, "s1").unwrap())
            .printer(false)
            .build()
            .unwrap();
        restored.invoke("more").await.unwrap();

        // The restored agent saw the earlier conversation…
        let request = &restored_model.requests()[0];
        let texts: Vec<String> = request
            .messages
            .iter()
            .map(|message| message.text())
            .collect();
        assert_eq!(
            texts,
            vec![
                "hello".to_string(),
                "hi there".to_string(),
                "more".to_string()
            ]
        );
        // …and its own history has both turns plus the new exchange.
        assert_eq!(restored.messages().len(), 4);
        restored.shutdown().await.unwrap();
        first.shutdown().await.unwrap();
    }
}
