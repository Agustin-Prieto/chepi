//! Bus guard rules and tests (RED first: API below does not exist yet).

/// The anti-loop limits of the caterva bus. Constants are defaults; the
/// caller may tune them per workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Max depth of bot→bot chains.
    pub max_chain_depth: u32,
    /// Max turns in one thread.
    pub max_turns_per_thread: u32,
    /// Max messages exchanged by one pair of bots in the current window.
    pub max_messages_per_pair: u32,
    /// Max messages one bot may send in the current hour.
    pub max_messages_per_bot_per_hour: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_chain_depth: 3,
            max_turns_per_thread: 40,
            max_messages_per_pair: 10,
            max_messages_per_bot_per_hour: 30,
        }
    }
}

/// The four measurements the guard check takes. Each counts what already
/// happened; a measurement that has reached its limit denies the next message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusMeasurements {
    /// Depth of the bot→bot chain the new message would extend.
    pub chain_depth: u32,
    /// Turns already in the target thread.
    pub thread_turns: u32,
    /// Messages already exchanged by this pair in the current window.
    pub pair_messages: u32,
    /// Messages the bot has already sent in the current hour.
    pub bot_hour_messages: u32,
}

/// A denial that names which limit was hit, with the measurement and limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusDenial {
    ChainDepth { depth: u32, limit: u32 },
    ThreadTurns { turns: u32, limit: u32 },
    PairRate { messages: u32, limit: u32 },
    HourlyCap { messages: u32, limit: u32 },
}

impl BusDenial {
    /// The human-readable name of the limit that was hit.
    pub fn limit_name(&self) -> &'static str {
        match self {
            BusDenial::ChainDepth { .. } => "chain depth",
            BusDenial::ThreadTurns { .. } => "turns per thread",
            BusDenial::PairRate { .. } => "rate per pair",
            BusDenial::HourlyCap { .. } => "hourly cap",
        }
    }
}

/// The verdict of the bus guard check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusVerdict {
    Allow,
    Deny(BusDenial),
}

/// The one bus guard check. Limits are examined in the design's order —
/// chain depth, turns per thread, rate per pair, hourly cap — and the first
/// limit hit names the verdict. There is no spend guard: usage is measured
/// and displayed, never auto-enforced.
pub fn check(m: &BusMeasurements, l: &Limits) -> BusVerdict {
    if m.chain_depth >= l.max_chain_depth {
        BusVerdict::Deny(BusDenial::ChainDepth {
            depth: m.chain_depth,
            limit: l.max_chain_depth,
        })
    } else if m.thread_turns >= l.max_turns_per_thread {
        BusVerdict::Deny(BusDenial::ThreadTurns {
            turns: m.thread_turns,
            limit: l.max_turns_per_thread,
        })
    } else if m.pair_messages >= l.max_messages_per_pair {
        BusVerdict::Deny(BusDenial::PairRate {
            messages: m.pair_messages,
            limit: l.max_messages_per_pair,
        })
    } else if m.bot_hour_messages >= l.max_messages_per_bot_per_hour {
        BusVerdict::Deny(BusDenial::HourlyCap {
            messages: m.bot_hour_messages,
            limit: l.max_messages_per_bot_per_hour,
        })
    } else {
        BusVerdict::Allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(depth: u32, turns: u32, pair: u32, hour: u32) -> Limits {
        Limits {
            max_chain_depth: depth,
            max_turns_per_thread: turns,
            max_messages_per_pair: pair,
            max_messages_per_bot_per_hour: hour,
        }
    }

    fn measurements(depth: u32, turns: u32, pair: u32, hour: u32) -> BusMeasurements {
        BusMeasurements {
            chain_depth: depth,
            thread_turns: turns,
            pair_messages: pair,
            bot_hour_messages: hour,
        }
    }

    #[test]
    fn nothing_measured_allows_the_message() {
        let verdict = check(&measurements(0, 0, 0, 0), &Limits::default());
        assert_eq!(verdict, BusVerdict::Allow);
    }

    #[test]
    fn chain_depth_at_its_limit_denies_naming_the_chain_depth_limit() {
        let verdict = check(&measurements(3, 0, 0, 0), &limits(3, 40, 10, 30));
        assert_eq!(
            verdict,
            BusVerdict::Deny(BusDenial::ChainDepth { depth: 3, limit: 3 })
        );
        let BusVerdict::Deny(denial) = verdict else {
            panic!("expected a denial");
        };
        assert_eq!(denial.limit_name(), "chain depth");
    }

    #[test]
    fn chain_depth_one_below_its_limit_allows() {
        let verdict = check(&measurements(2, 0, 0, 0), &limits(3, 40, 10, 30));
        assert_eq!(verdict, BusVerdict::Allow);
    }

    #[test]
    fn thread_turns_at_its_limit_denies_naming_the_turns_limit() {
        let verdict = check(&measurements(0, 40, 0, 0), &limits(3, 40, 10, 30));
        assert_eq!(
            verdict,
            BusVerdict::Deny(BusDenial::ThreadTurns {
                turns: 40,
                limit: 40
            })
        );
        let BusVerdict::Deny(denial) = verdict else {
            panic!("expected a denial");
        };
        assert_eq!(denial.limit_name(), "turns per thread");
    }

    #[test]
    fn pair_rate_at_its_limit_denies_naming_the_pair_rate_limit() {
        let verdict = check(&measurements(0, 0, 10, 0), &limits(3, 40, 10, 30));
        assert_eq!(
            verdict,
            BusVerdict::Deny(BusDenial::PairRate {
                messages: 10,
                limit: 10
            })
        );
        let BusVerdict::Deny(denial) = verdict else {
            panic!("expected a denial");
        };
        assert_eq!(denial.limit_name(), "rate per pair");
    }

    #[test]
    fn hourly_cap_at_its_limit_denies_naming_the_hourly_cap_limit() {
        let verdict = check(&measurements(0, 0, 0, 30), &limits(3, 40, 10, 30));
        assert_eq!(
            verdict,
            BusVerdict::Deny(BusDenial::HourlyCap {
                messages: 30,
                limit: 30
            })
        );
        let BusVerdict::Deny(denial) = verdict else {
            panic!("expected a denial");
        };
        assert_eq!(denial.limit_name(), "hourly cap");
    }

    #[test]
    fn limits_are_checked_in_spec_order_depth_turns_pair_hour() {
        // Depth and hourly cap both exceeded: the verdict names chain depth.
        let verdict = check(&measurements(5, 0, 0, 99), &limits(3, 40, 10, 30));
        assert_eq!(
            verdict,
            BusVerdict::Deny(BusDenial::ChainDepth { depth: 5, limit: 3 })
        );

        // Pair rate and hourly cap both exceeded: the verdict names pair rate.
        let verdict = check(&measurements(0, 0, 12, 99), &limits(3, 40, 10, 30));
        assert_eq!(
            verdict,
            BusVerdict::Deny(BusDenial::PairRate {
                messages: 12,
                limit: 10
            })
        );
    }

    #[test]
    fn every_measurement_over_its_limit_still_denies() {
        let verdict = check(&measurements(9, 99, 99, 99), &limits(3, 40, 10, 30));
        assert!(matches!(verdict, BusVerdict::Deny(_)));
    }
}
