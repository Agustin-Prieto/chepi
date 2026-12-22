//! Work transcripts: append-only JSONL, one file per work under the state
//! dir (design §7). The database keeps the pointer and index fields; this
//! module owns the files. Plain `fs` writes — the daemon calls it from its
//! own runtime context.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use chepi_core::ids::WorkId;

use crate::error::StoreError;

/// The transcript writer rooted at the store's state dir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcripts {
    state_dir: PathBuf,
}

impl Transcripts {
    pub fn new(state_dir: impl Into<PathBuf>) -> Self {
        Self {
            state_dir: state_dir.into(),
        }
    }

    /// The relative pointer stored in the `works` table: `works/<id>.jsonl`.
    pub fn pointer_for(&self, work_id: &WorkId) -> Result<String, StoreError> {
        check_id(work_id)?;
        Ok(format!("works/{}.jsonl", work_id.as_str()))
    }

    /// The absolute path of one work's JSONL file under the state dir.
    pub fn path_for(&self, work_id: &WorkId) -> Result<PathBuf, StoreError> {
        check_id(work_id)?;
        Ok(self
            .state_dir
            .join("works")
            .join(format!("{}.jsonl", work_id.as_str())))
    }

    /// Appends one JSON value as one JSONL line, creating the file (and
    /// the `works/` directory) on first write.
    pub fn append(&self, work_id: &WorkId, value: &serde_json::Value) -> Result<(), StoreError> {
        let path = self.path_for(work_id)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        let line = serde_json::to_string(value)?;
        writeln!(file, "{line}")?;
        Ok(())
    }

    /// Reads back every JSONL line of a work's transcript, in order.
    /// A work with no transcript yet reads as empty.
    pub fn read(&self, work_id: &WorkId) -> Result<Vec<serde_json::Value>, StoreError> {
        let path = self.path_for(work_id)?;
        if !path.exists() {
            return Ok(Vec::new());
        }
        let contents = fs::read_to_string(&path)?;
        let mut values = Vec::new();
        for line in contents.lines() {
            if line.is_empty() {
                continue;
            }
            values.push(serde_json::from_str(line)?);
        }
        Ok(values)
    }
}

/// Work ids name transcript files, so they must stay inside
/// `state_dir/works/`: no separators, no `..`, no control characters —
/// the same rule the key file names follow (chepi-port `keys.rs`).
fn check_id(work_id: &WorkId) -> Result<(), StoreError> {
    let id = work_id.as_str();
    let valid = !id.is_empty()
        && !id.contains('/')
        && !id.contains('\\')
        && id != "."
        && id != ".."
        && !id.chars().any(char::is_control);
    if valid {
        Ok(())
    } else {
        Err(StoreError::new(format!(
            "invalid work id \"{id}\" for a transcript path"
        )))
    }
}
