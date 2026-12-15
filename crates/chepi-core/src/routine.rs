//! Routines: a scheduled job on a bot, with an on/off toggle. All times are
//! unix seconds passed in by the caller — the core has no clock.

use crate::ids::{BotId, RoutineId};

/// A scheduled job on a bot, with an on/off toggle. A routine's toggle is
/// independent of the bot's `enabled` flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routine {
    pub id: RoutineId,
    pub bot: BotId,
    pub label: String,
    /// The on/off toggle.
    pub enabled: bool,
    /// Cadence: the job is due again this many seconds after its last run.
    pub every_secs: u64,
    /// Unix seconds of the last run, if it ever ran.
    pub last_run: Option<u64>,
}

impl Routine {
    /// Flip the on/off toggle.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Whether the routine should fire at `now_secs`. A disabled routine is
    /// never due; an enabled one that never ran is due now; otherwise it is
    /// due exactly when the cadence interval has elapsed since the last run.
    pub fn is_due(&self, now_secs: u64) -> bool {
        if !self.enabled {
            return false;
        }
        match self.last_run {
            None => true,
            Some(last) => now_secs >= last.saturating_add(self.every_secs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{BotId, RoutineId};

    fn routine(enabled: bool, every_secs: u64, last_run: Option<u64>) -> Routine {
        Routine {
            id: RoutineId::new("r1"),
            bot: BotId::new("b1"),
            label: "morning digest".to_string(),
            enabled,
            every_secs,
            last_run,
        }
    }

    #[test]
    fn a_routine_that_never_ran_is_due_now() {
        let r = routine(true, 60, None);
        assert!(r.is_due(0));
        assert!(r.is_due(9_000_000_000));
    }

    #[test]
    fn a_disabled_routine_is_never_due() {
        let mut r = routine(false, 60, None);
        assert!(!r.is_due(0));
        assert!(!r.is_due(9_000_000_000));

        // Toggling off a due routine stops it; toggling on revives it.
        r.enabled = true;
        assert!(r.is_due(100));
        r.set_enabled(false);
        assert!(!r.is_due(100));
        r.set_enabled(true);
        assert!(r.is_due(100));
    }

    #[test]
    fn not_due_before_the_interval_elapses() {
        let r = routine(true, 60, Some(1_000));
        assert!(!r.is_due(1_000));
        assert!(!r.is_due(1_059));
    }

    #[test]
    fn due_at_exactly_the_interval_boundary() {
        let r = routine(true, 60, Some(1_000));
        assert!(r.is_due(1_060));
        assert!(r.is_due(1_061));
    }

    #[test]
    fn set_enabled_changes_the_toggle() {
        let mut r = routine(true, 60, None);
        r.set_enabled(false);
        assert!(!r.enabled);
        r.set_enabled(true);
        assert!(r.enabled);
    }
}
