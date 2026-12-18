//! The routine scheduler (design §5 "a routine fires"): one tick walks
//! every routine in the store, checks the cadence on the injected clock
//! and fires the due ones through the same run pipeline as a chat — as
//! an unattended routine-origin Work. The daemon binary ticks it every
//! 15 seconds (main.rs); tests call `tick` directly with a pinned clock.

use std::collections::HashSet;
use std::sync::Arc;

use crate::chat::{self, RunOrigin};
use crate::error::ApiError;
use crate::state::DaemonState;

/// One scheduler pass over the whole store. Returns how many routines
/// fired. A bot that is disabled, has no brain, or is already running a
/// work skips its due routines without touching `last_run` — the routine
/// stays due and fires on a later tick. A store failure listing the bots
/// is returned; a failure on one routine's fire is skipped so one bad row
/// does not stop the pass.
pub fn tick(state: &Arc<DaemonState>) -> Result<usize, ApiError> {
    let now = (state.clock)();
    let bots = state.store.list_bots()?;
    let mut fired = 0usize;
    // One run per bot at a time (the chat guard, §5): routines of a bot
    // this tick already fired are skipped and stay due for a later tick.
    let mut started_here: HashSet<String> = HashSet::new();
    for bot in &bots {
        // The store only lists a bot's routines (`list_routines(bot)`), so
        // the pass iterates the bots — no `list_all_routines` exists.
        for routine in state.store.list_routines(&bot.id)? {
            if !routine.is_due(now) {
                continue;
            }
            // The bot's own enabled flag and brain are checked here, not
            // inside `start_work_run`: a disabled or brainless bot must
            // skip silently without advancing last_run (S4).
            if !bot.enabled || bot.brain.is_none() {
                continue;
            }
            if started_here.contains(bot.id.as_str()) {
                continue;
            }
            // The routine's label is the task instruction sent to the bot:
            // one user message whose text is the label (a "Morning
            // briefing" routine makes the bot do its morning briefing).
            match chat::start_work_run(
                state,
                bot.clone(),
                routine.label.clone(),
                RunOrigin::Routine,
            ) {
                Ok(_) => {}
                // A lost race (a work started between our check and the
                // fire) leaves the routine due for the next tick.
                Err(_) => continue,
            }
            started_here.insert(bot.id.as_str().to_string());
            let mut fired_routine = routine;
            fired_routine.last_run = Some(now);
            if let Err(error) = state.store.put_routine(&fired_routine) {
                eprintln!(
                    "chepi-daemon: scheduler: could not record last_run for routine {}: {error}",
                    fired_routine.id.as_str()
                );
                continue;
            }
            fired += 1;
        }
    }
    Ok(fired)
}
