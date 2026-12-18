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

use chepi_core::guards::{self, BusDenial, BusMeasurements, Limits};
use chepi_core::ids::BotId;
use chepi_runtime::{BusAck, BusRequest};
use chepi_store::repos::BusEntry;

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
    // One running work per bot (the chat guard, §5): a busy target is
    // refused before anything is recorded.
    if state
        .store
        .running_works()
        .map_err(|error| format!("could not read the running works: {error}"))?
        .iter()
        .any(|work| work.bot == target_id)
    {
        return Err(format!("bot \"{target_id}\" already has a work running"));
    }

    // The thread this message continues: the sender's bus thread when the
    // run itself was triggered by a bus message, else a fresh thread. The
    // depth is the depth the new message would have (§5): the triggering
    // message's depth + 1, or 1 for a message with no parent.
    let (thread, depth) = match origin {
        RunOrigin::Bot { thread, depth, .. } => (thread.clone(), depth.saturating_add(1)),
        _ => (state.next_bus_thread_id(), 1),
    };

    // The four guards (S4), measured at the daemon's clock.
    let measure = |error| format!("could not measure the bus guards: {error}");
    let measurements = BusMeasurements {
        chain_depth: depth,
        thread_turns: state.store.bus_thread_turns(&thread).map_err(measure)?,
        pair_messages: state
            .store
            .bus_pair_messages(sender, &target_id, now)
            .map_err(measure)?,
        bot_hour_messages: state
            .store
            .bus_bot_hour_messages(sender, now)
            .map_err(measure)?,
    };
    if let guards::BusVerdict::Deny(denial) = guards::check(&measurements, &Limits::default()) {
        return Err(denial_message(&denial));
    }

    state
        .store
        .insert_bus_message(&BusEntry {
            from_bot: sender.clone(),
            to_bot: target_id.clone(),
            text: request.text.clone(),
            thread: thread.clone(),
            depth,
            at_secs: now,
        })
        .map_err(|error| format!("could not record the bus message: {error}"))?;

    // The target's Work (S2), detached: `start_work_run` spawns the run
    // task and returns once the work is started.
    chat::start_work_run(
        state,
        target,
        request.text,
        RunOrigin::Bot {
            from: sender.clone(),
            thread: thread.clone(),
            depth,
        },
    )
    .map_err(|error| error.message)?;
    Ok(BusAck {
        delivered: true,
        detail: format!(
            "delivered to \"{target_id}\" in thread \"{thread}\" (depth {depth})"
        ),
    })
}

/// Peer check (S1): both bots are members of one caterva — the caterva is
/// the default peer graph (§3). A bot with no caterva has no peers.
fn is_peer(
    state: &Arc<DaemonState>,
    a: &BotId,
    b: &BotId,
) -> Result<bool, String> {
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
