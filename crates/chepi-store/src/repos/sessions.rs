//! The session key-value repository (`session_kv`, v1.5 §6 session.rs):
//! the byte-level backend the strands `Storage` implementation in the
//! daemon persists conversation snapshots into. Keys are opaque strings;
//! values are raw bytes.

use rusqlite::params;

use crate::error::StoreError;
use crate::store::Store;

impl Store {
    /// Stores (or overwrites) the bytes under `key`, recording `now_secs`
    /// as the last-write time.
    pub fn kv_put(&self, key: &str, value: &[u8], now_secs: u64) -> Result<(), StoreError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO session_kv (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value,
                                             updated_at = excluded.updated_at",
                params![key, value, now_secs as i64],
            )?;
            Ok(())
        })
    }

    /// The bytes stored under `key`, if any.
    pub fn kv_get(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached("SELECT value FROM session_kv WHERE key = ?1")?;
            let mut rows = stmt.query(params![key])?;
            match rows.next()? {
                Some(row) => Ok(Some(row.get(0)?)),
                None => Ok(None),
            }
        })
    }

    /// Removes `key`; deleting a missing key is a no-op.
    pub fn kv_delete(&self, key: &str) -> Result<(), StoreError> {
        self.with_conn(|conn| {
            conn.execute("DELETE FROM session_kv WHERE key = ?1", params![key])?;
            Ok(())
        })
    }

    /// The keys under `prefix`, ascending (the order the strands storage
    /// trait's `list` requires).
    pub fn kv_list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.with_conn(|conn| {
            let sql =
                "SELECT key FROM session_kv WHERE key >= ?1 AND substr(key, 1, length(?1)) = ?1 \
                 ORDER BY key"
                    .to_string();
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params![prefix], |row| row.get(0))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prefix_list_never_includes_keys_beyond_it() {
        // The string-comparison prefix trick: "session/" sorts before
        // "session0", which must not match.
        let scratch = std::env::temp_dir().join(format!(
            "chepi-store-kv-test-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos(),
            std::process::id()
        ));
        std::fs::create_dir_all(&scratch).unwrap();
        let store = Store::open(crate::store::StoreConfig {
            db_path: scratch.join("chepi.db"),
            state_dir: scratch.clone(),
        })
        .unwrap();
        store.kv_put("session/", b"x", 1).unwrap();
        store.kv_put("session0", b"x", 1).unwrap();
        store.kv_put("session/a", b"x", 1).unwrap();
        assert_eq!(
            store.kv_list("session/").unwrap(),
            vec!["session/".to_string(), "session/a".to_string()]
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
