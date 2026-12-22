//! The connections repository over the core `ProviderConnection` (§7, §8).
//! The table holds kind/label/account/base_url and never key material:
//! `account` only names where the credential lives (keychain or key file),
//! read at call time through the `KeySource` port.

use rusqlite::{Row, params};

use chepi_core::domain::{ConnectionKind, ProviderConnection};
use chepi_core::ids::ConnectionId;

use crate::error::StoreError;
use crate::store::Store;

impl Store {
    /// Upserts a connection; `created_at` keeps its original value when
    /// the connection already exists.
    pub fn put_connection(
        &self,
        connection: &ProviderConnection,
        now_secs: u64,
    ) -> Result<(), StoreError> {
        let (kind, base_url, unmapped) = kind_columns(&connection.kind);
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO connections (id, kind, base_url, unmapped, label, account, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                     kind = excluded.kind, base_url = excluded.base_url,
                     unmapped = excluded.unmapped, label = excluded.label,
                     account = excluded.account",
                params![
                    connection.id.as_str(),
                    kind,
                    base_url,
                    unmapped,
                    connection.label,
                    connection.account,
                    now_secs as i64,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_connection(
        &self,
        id: &ConnectionId,
    ) -> Result<Option<ProviderConnection>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, kind, base_url, unmapped, label, account
                 FROM connections WHERE id = ?1",
            )?;
            let mut rows = stmt.query(params![id.as_str()])?;
            match rows.next()? {
                Some(row) => Ok(Some(connection_from_row(row)?)),
                None => Ok(None),
            }
        })
    }

    pub fn list_connections(&self) -> Result<Vec<ProviderConnection>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, kind, base_url, unmapped, label, account
                 FROM connections ORDER BY id",
            )?;
            let rows = stmt.query_map([], |row| {
                connection_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

/// Splits a `ConnectionKind` into (kind, base_url, unmapped).
fn kind_columns(kind: &ConnectionKind) -> (&'static str, Option<&str>, Option<&str>) {
    match kind {
        ConnectionKind::OpenRouter => ("openrouter", None, None),
        ConnectionKind::OpenAiCompatible { base_url } => {
            ("openai_compatible", Some(base_url), None)
        }
        ConnectionKind::Anthropic => ("anthropic", None, None),
        ConnectionKind::Unmapped(value) => ("unmapped", None, Some(value)),
    }
}

fn connection_from_row(row: &Row<'_>) -> Result<ProviderConnection, StoreError> {
    let id: String = row.get(0)?;
    let kind: String = row.get(1)?;
    let base_url: Option<String> = row.get(2)?;
    let unmapped: Option<String> = row.get(3)?;
    let kind = match kind.as_str() {
        "openrouter" => ConnectionKind::OpenRouter,
        "openai_compatible" => ConnectionKind::OpenAiCompatible {
            base_url: base_url.ok_or_else(|| {
                StoreError::new(format!(
                    "connection \"{id}\" is openai_compatible without a base_url"
                ))
            })?,
        },
        "anthropic" => ConnectionKind::Anthropic,
        "unmapped" => ConnectionKind::Unmapped(unmapped.ok_or_else(|| {
            StoreError::new(format!("connection \"{id}\" is unmapped without a value"))
        })?),
        other => {
            return Err(StoreError::new(format!(
                "connection \"{id}\" has unknown kind \"{other}\""
            )));
        }
    };
    Ok(ProviderConnection {
        id: ConnectionId::new(id),
        kind,
        label: row.get(4)?,
        account: row.get(5)?,
    })
}
