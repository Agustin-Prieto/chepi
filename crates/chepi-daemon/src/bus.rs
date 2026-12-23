//! The caterva bus handler (design §5, v2): the sink the runtime's
//! `send_to_bot` tool calls. The pipeline of one bus message:
//!
//! 1. Peer check (S1): the target exists, is enabled, has a brain, and
//!    shares a caterva with the sender (membership = a caterva whose
//!    `bot_ids` contains both; a bot with no caterva has no peers).
//! 2. The four guards (S4), measured from the stored bus messages at the
//!    daemon's clock and checked against `Limits::default()`; a denial
//!    names the limit hit, with the numbers, so the model sees it.
//! 3. The bus row is recorded (S5): sender, target, text, thread, depth,
//!    time.
//! 4. A Work starts on the target bot with the text as the prompt and the
//!    `bot` origin (S2), detached — the sender's tool returns as soon as
//!    the work is started and never waits for the target's run. The
//!    existing "one running work per bot" guard applies: a busy target is
//!    refused with a clear error.
//!
//! Thread/depth plumbing: a run triggered by a bus message continues its
//! thread; its replies get the triggering message's depth + 1. A chat,
//! routine or root run's message opens a fresh thread at depth 1.

use std::sync::Arc;

use chepi_core::guards::BusDenial;
use chepi_core::ids::BotId;
use chepi_runtime::{BusAck, BusRequest};
use chepi_store::repos::{BusDeliveryError, BusEntry, MessageOrigin, MessageRecord, MessageRole};

use crate::chat::{self, RunOrigin};
use crate::state::DaemonState;

/// Delivers one bus message from `sender`'s run. The ack's detail is the
/// string the `send_to_bot` tool returns to the model; an error names the
/// reason (the peer check, a guard limit, or the busy guard).
pub fn deliver(
    state: &Arc<DaemonState>,
    sender: &BotId,
    request: BusRequest,
    origin: &RunOrigin,
) -> Result<BusAck, String> {
    let now = (state.clock)();
    let target_id = BotId::new(request.to.clone());

    // Peer check (S1), before anything is measured or recorded.
    let target = state
        .store
        .get_bot(&target_id)
        .map_err(|error| format!("could not read bot \"{target_id}\": {error}"))?
        .ok_or_else(|| format!("no bot \"{target_id}\" to message"))?;
    if !target.enabled {
        return Err(format!("bot \"{target_id}\" is disabled"));
    }
    if target.brain.is_none() {
        return Err(format!("bot \"{target_id}\" has no brain"));
    }
    if !is_peer(state, sender, &target_id)? {
        return Err(format!(
            "bot \"{target_id}\" is not a peer of \"{sender}\": no shared caterva"
        ));
    }
    // The thread this message continues: the sender's bus thread when the
    // run itself was triggered by a bus message, else a fresh thread. The
    // depth is the depth the new message would have (§5): the triggering
    // message's depth + 1, or 1 for a message with no parent.
    let (thread, depth) = match origin {
        RunOrigin::Bot { thread, depth, .. } => (thread.clone(), depth.saturating_add(1)),
        _ => (state.next_bus_thread_id(), 1),
    };

    // One transaction (package 3 S4): the busy check, the guard
    // measurements, the bus row and the target's work start commit
    // together — either the bus row AND the target work land, or
    // neither. This also closes the check-then-act window where a second
    // message slipped in between the busy check and the work insert.
    let work = chepi_core::domain::Work {
        id: state.next_work_id(),
        bot: target_id.clone(),
        status: chepi_core::domain::WorkStatus::Running,
    };
    let entry = BusEntry {
        from_bot: sender.clone(),
        to_bot: target_id.clone(),
        text: request.text.clone(),
        thread: thread.clone(),
        depth,
        at_secs: now,
    };
    let message = MessageRecord {
        id: None,
        bot: target_id.clone(),
        chat: None,
        origin: MessageOrigin::Work,
        work: Some(work.id.clone()),
        role: MessageRole::User,
        text: request.text.clone(),
        usage: chepi_core::domain::Usage::default(),
        at_secs: now,
    };
    state
        .store
        .deliver_bus_message(&work, &entry, &message, sender, &target_id, now)
        .map_err(|error: BusDeliveryError| match error {
            BusDeliveryError::Busy => {
                format!("bot \"{target_id}\" already has a work running")
            }
            BusDeliveryError::Guard(denial) => denial_message(&denial),
            BusDeliveryError::Store(error) => {
                format!("could not record the bus message: {error}")
            }
        })?;

    // The target's Work, detached: the run task is spawned after the
    // transaction committed.
    chat::start_work_run_detached(
        state,
        target,
        work,
        RunOrigin::Bot {
            from: sender.clone(),
            thread: thread.clone(),
            depth,
        },
    )
    .map_err(|error| error.message)?;
    Ok(BusAck {
        delivered: true,
        detail: format!("delivered to \"{target_id}\" in thread \"{thread}\" (depth {depth})"),
    })
}

/// Peer check (S1): both bots are members of one caterva — the caterva is
/// the default peer graph (§3). A bot with no caterva has no peers.
fn is_peer(state: &Arc<DaemonState>, a: &BotId, b: &BotId) -> Result<bool, String> {
    let catervas = state
        .store
        .list_catervas()
        .map_err(|error| format!("could not read the catervas: {error}"))?;
    Ok(catervas.iter().any(|caterva| {
        caterva.bot_ids.iter().any(|bot| bot == a) && caterva.bot_ids.iter().any(|bot| bot == b)
    }))
}

/// The denial reason the model sees: the limit's name with the
/// measurement and the limit (S4: "a denial names the limit hit").
fn denial_message(denial: &BusDenial) -> String {
    let (measured, limit) = match denial {
        BusDenial::ChainDepth { depth, limit } => (*depth, *limit),
        BusDenial::ThreadTurns { turns, limit } => (*turns, *limit),
        BusDenial::PairRate { messages, limit } => (*messages, *limit),
        BusDenial::HourlyCap { messages, limit } => (*messages, *limit),
    };
    format!(
        "bus message denied: {} limit reached ({} of {})",
        denial.limit_name(),
        measured,
        limit
    )
}
