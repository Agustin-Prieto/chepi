//! The startup sweep: a daemon crash or restart can leave works marked
//! Running with no loop behind them — left alone, every such bot stays
//! wedged as "running" (chats are rejected with a conflict) forever. At
//! startup each stale work is marked Failed and an audit row records the
//! correction. Extracted from the binary so tests can exercise it.

use std::sync::Arc;

use chepi_core::domain::{AuditOutcome, WorkStatus};
use chepi_store::repos::AuditRecord;

use crate::error::ApiError;
use crate::state::DaemonState;

/// Marks every stale Running work Failed (with an audit row each) and
/// returns how many works were swept. A store failure on one work is
/// logged and does not stop the sweep of the rest; a failure listing the
/// works is returned to the caller (the daemon logs it and keeps
/// serving — the sweep is best-effort).
pub fn sweep_stale_running_works(state: &Arc<DaemonState>) -> Result<usize, ApiError> {
    let stale = state.store.running_works()?;
    let now = (state.clock)();
    for work in &stale {
        if let Err(error) = state
            .store
            .set_work_status(&work.id, WorkStatus::Failed, now)
        {
            eprintln!(
                "chepi-daemon: startup sweep: could not fail work {}: {error}",
                work.id.as_str()
            );
            continue;
        }
        if let Err(error) = state.store.insert_audit(&AuditRecord {
            id: None,
            at_secs: now,
            bot: work.bot.clone(),
            what: "startup sweep: work left running by a previous daemon".to_string(),
            computer: None,
            outcome: AuditOutcome::Error,
        }) {
            eprintln!(
                "chepi-daemon: startup sweep: could not audit work {}: {error}",
                work.id.as_str()
            );
        }
        eprintln!(
            "chepi-daemon: startup sweep: work {} left running by a previous daemon; marked failed",
            work.id.as_str()
        );
    }
    Ok(stale.len())
}
