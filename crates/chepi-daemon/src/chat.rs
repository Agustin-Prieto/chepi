//! The chat run pipeline (design §5 human-chats-with-a-bot flow): a
//! `POST /api/bots/:id/chat` becomes a persisted `Work`, a spawned task
//! runs the bot's runtime, and every runtime event streams into the SSE
//! hub while the timeline rows, the usage/runs ledger and the JSONL
//! transcript are written through the store. A permission question
//! persists and pauses the loop; `POST /api/questions/:id/answer` resumes
//! it through the runtime's decision channel.

use std::sync::Arc;
use std::sync::Mutex;

use chepi_core::domain::{
    AuditEntry, Bot, ChatSession, Decision, Question, Usage, Work, WorkStatus,
};
use chepi_core::ids::{BotId, ChatSessionId, WorkId};
use chepi_port::events::RuntimeEvent;
use chepi_runtime::{
    AuditSink, BusRequest, BusSink, DecisionSource, EventSink, QuestionSink, RuntimeDeps,
    SessionPersistence, StrandsRuntime,
};
use chepi_store::repos::{
    AuditRecord, MessageOrigin, MessageRecord, MessageRole, RunRecord, StartWorkError, UsageEntry,
};
use serde_json::json;

use crate::error::ApiError;
use crate::state::DaemonState;

/// The handle the API handler awaits: the final message arrives when the
/// run finishes — including after a human answers a question.
pub struct ChatStart {
    pub work_id: WorkId,
    pub bot_id: BotId,
    pub result: tokio::sync::oneshot::Receiver<Result<String, String>>,
}

/// Where a run came from (design §7: timeline rows record their origin).
/// The origin names the persisted timeline message rows and the `origin`
/// field on the `work.started`/`work.finished` SSE events. A bot-to-bot
/// run carries its bus context: the sender, the thread it continues and
/// the depth of the message that triggered it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOrigin {
    Chat,
    Routine,
    /// A bot-to-bot bus message (v2): the run was triggered by a message
    /// from `from` in `thread` whose depth is `depth`; its own bus replies
    /// continue the thread at depth + 1. The runs table (free-text origin)
    /// carries "bot"; timeline rows use the work origin — the messages
    /// table CHECK is chat|routine|work.
    Bot {
        from: BotId,
        thread: String,
        depth: u32,
    },
}

impl RunOrigin {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunOrigin::Chat => "chat",
            RunOrigin::Routine => "routine",
            RunOrigin::Bot { .. } => "bot",
        }
    }

    fn message_origin(&self) -> MessageOrigin {
        match self {
            RunOrigin::Chat => MessageOrigin::Chat,
            RunOrigin::Routine => MessageOrigin::Routine,
            // The messages table CHECK is chat|routine|work; the bus
            // origin lives on the runs row and the SSE payloads.
            RunOrigin::Bot { .. } => MessageOrigin::Work,
        }
    }

    /// The sender of the bus message that triggered the run, when it came
    /// from the bus (the SPA badge shows it).
    fn bus_sender(&self) -> Option<&BotId> {
        match self {
            RunOrigin::Bot { from, .. } => Some(from),
            _ => None,
        }
    }
}

/// The `work.started`/`work.finished` payload for this run, with the bus
/// sender included when the run came from the bus.
fn work_payload(origin: &RunOrigin, bot_id: &str, work_id: &str) -> serde_json::Value {
    let mut payload = json!({
        "bot_id": bot_id,
        "id": work_id,
        "origin": origin.as_str(),
    });
    if let Some(sender) = origin.bus_sender() {
        payload["from_bot"] = json!(sender.as_str());
    }
    payload
}

/// Starts one run for `bot` with `content`, whatever the trigger (a chat
/// message, a routine fire — design §5). Guards run here (enabled, brain,
/// not already running); the run itself happens in a spawned task so the
/// SSE stream can be consumed concurrently — a routine fire never waits
/// for it.
pub fn start_work_run(
    state: &Arc<DaemonState>,
    bot: Bot,
    content: String,
    origin: RunOrigin,
) -> Result<ChatStart, ApiError> {
    if !bot.enabled {
        return Err(ApiError::conflict(format!(
            "bot \"{}\" is disabled",
            bot.id
        )));
    }
    if bot.brain.is_none() {
        return Err(ApiError::conflict(format!(
            "bot \"{}\" has no brain",
            bot.id
        )));
    }
    let now = (state.clock)();
    let work = Work {
        id: state.next_work_id(),
        bot: bot.id.clone(),
        status: WorkStatus::Running,
    };
    // A chat shares the bot's persistent session («its mind», §5); a
    // routine decides its own Work (§5 "a routine fires") and does not
    // turn the conversation.
    let chat_id = match &origin {
        RunOrigin::Chat => Some(ChatSessionId::new(format!("chat-{}", bot.id.as_str()))),
        // A routine decides its own Work (§5 "a routine fires") and a bus
        // message opens a Work on the target: neither turns the
        // conversation.
        _ => None,
    };
    // The user turn lands before the loop starts (§7: timeline rows record
    // their origin and the work that produced them). For a routine the
    // content is the routine's label — the task instruction sent to the
    // bot (e.g. "Morning briefing" makes the bot do its briefing).
    //
    // One transaction (package 3 S2): the running check, the work row, the
    // chat and this timeline row commit together, so two concurrent
    // starts for one bot let exactly one through — the loser gets the
    // conflict and leaves no partial rows behind.
    let message = MessageRecord {
        id: None,
        bot: bot.id.clone(),
        chat: chat_id.clone(),
        origin: origin.message_origin(),
        work: Some(work.id.clone()),
        role: MessageRole::User,
        text: content.clone(),
        usage: Usage::default(),
        at_secs: now,
    };
    let chat = state
        .store
        .start_work_exclusive(&work, chat_id.as_ref(), &message, now)
        .map_err(|error| match error {
            StartWorkError::BotBusy(_) => {
                ApiError::conflict(format!("bot \"{}\" already has a work running", bot.id))
            }
            StartWorkError::Other(error) => error.into(),
        })?;
    state
        .store
        .append_transcript(&work.id, &json!({"type": "work.started", "at": now}), now)?;
    state.hub.send(
        "work.started",
        work_payload(&origin, bot.id.as_str(), work.id.as_str()),
    );
    state.hub.send(
        "bot.status",
        json!({"id": bot.id.as_str(), "enabled": true, "status": "running"}),
    );

    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    // What a panic-closed run needs to finalize (S5): the run task owns
    // its own copies, so these clones exist only for the failure path.
    let fail_state = Arc::clone(state);
    let state = Arc::clone(state);
    let run_bot = bot.clone();
    let run_work = work.clone();
    let fail_bot = bot.clone();
    let fail_work = work.clone();
    let fail_origin = origin.clone();
    tokio::spawn(async move {
        // Panic isolation (package 3 S5): a panic inside the loop must not
        // wedge the work `Running` until the next startup sweep — it
        // becomes a failed run naming the panic.
        let outcome = match tokio::task::spawn(async move {
            run(state, run_bot, run_work, chat, content, origin).await
        })
        .await
        {
            Ok(outcome) => outcome,
            Err(join_error) => {
                let reason = match join_error.try_into_panic() {
                    Ok(payload) => panic_message(&payload),
                    Err(_) => "the run task was cancelled".to_string(),
                };
                // The loop never reached its own fail_run: close the run
                // here so the work ends Failed and the bot is chattable.
                let started = (fail_state.clock)();
                fail_run(
                    &fail_state,
                    &fail_bot,
                    &fail_work,
                    started,
                    Usage::default(),
                    reason,
                    fail_origin,
                )
                .await
            }
        };
        let _ = result_tx.send(outcome);
    });
    Ok(ChatStart {
        bot_id: bot.id.clone(),
        work_id: work.id.clone(),
        result: result_rx,
    })
}

/// Spawns the run for a work that a transaction already persisted (the
/// bus delivery composite): the work row, chat row (none here) and user
/// timeline row exist; this only broadcasts the started events and
/// spawns the loop. Failures here are unexpected (the transaction
/// guaranteed the invariants) and are surfaced to the caller.
pub fn start_work_run_detached(
    state: &Arc<DaemonState>,
    bot: Bot,
    work: Work,
    origin: RunOrigin,
) -> Result<(), ApiError> {
    state.hub.send(
        "work.started",
        work_payload(&origin, bot.id.as_str(), work.id.as_str()),
    );
    state.hub.send(
        "bot.status",
        json!({"id": bot.id.as_str(), "enabled": true, "status": "running"}),
    );
    let content = state
        .store
        .first_work_message_text(&work.id)?
        .ok_or_else(|| ApiError::internal("the bus work has no user message"))?;
    let (result_tx, _result_rx) = tokio::sync::oneshot::channel();
    let state = Arc::clone(state);
    let run_bot = bot.clone();
    let run_work = work.clone();
    tokio::spawn(async move {
        let outcome = run(state, run_bot, run_work, None, content, origin).await;
        if let Some(reason) = outcome.as_ref().err() {
            tracing::error!("bus run failed: {reason}");
        }
        let _ = result_tx.send(outcome);
    });
    Ok(())
}

/// One full run: deps with sinks wired to the hub and the store, the
/// runtime loop, and the finalization (timeline, ledger, statuses, SSE).
async fn run(
    state: Arc<DaemonState>,
    bot: Bot,
    work: Work,
    chat: Option<ChatSession>,
    content: String,
    origin: RunOrigin,
) -> Result<String, String> {
    let started = (state.clock)();
    let streamed = Arc::new(Mutex::new(String::new()));
    // The run's token total: every model call reports its `Usage` and the
    // sink accumulates (§8: the runtime reports what the model reports).
    let usage_total = Arc::new(Mutex::new(Usage::default()));
    let (decisions_tx, decisions_rx) = tokio::sync::mpsc::unbounded_channel::<Decision>();
    let decisions: DecisionSource = Arc::new(tokio::sync::Mutex::new(decisions_rx));

    let events: EventSink = {
        let state = Arc::clone(&state);
        let bot = bot.id.clone();
        let work = work.id.clone();
        let streamed = Arc::clone(&streamed);
        let usage_total = Arc::clone(&usage_total);
        Arc::new(move |event| {
            let now = (state.clock)();
            match &event {
                RuntimeEvent::MessageDelta { text } => {
                    streamed.lock().unwrap().push_str(text);
                    persist_and_send(
                        &state,
                        &work,
                        now,
                        "message.delta",
                        json!({"bot_id": bot.as_str(), "work_id": work.as_str(), "delta": text}),
                    );
                }
                RuntimeEvent::ToolStarted { name, id } => persist_and_send(
                    &state,
                    &work,
                    now,
                    "tool.started",
                    json!({"bot_id": bot.as_str(), "work_id": work.as_str(),
                           "tool": {"id": id, "name": name, "status": "running"}}),
                ),
                RuntimeEvent::ToolFinished { name, id, ok } => persist_and_send(
                    &state,
                    &work,
                    now,
                    "tool.finished",
                    json!({"bot_id": bot.as_str(), "work_id": work.as_str(),
                           "tool": {"id": id, "name": name,
                                    "status": if *ok { "ok" } else { "error" }}}),
                ),
                // The canonical question.created comes from the questions
                // sink (it carries the daemon-remapped id); here the event
                // only reaches the transcript.
                RuntimeEvent::QuestionCreated { id, tool, .. } => persist(
                    &state,
                    &work,
                    now,
                    json!({"type": "question.created", "runtime_id": id, "tool": tool}),
                ),
                RuntimeEvent::WorkFinished { result } => persist(
                    &state,
                    &work,
                    now,
                    json!({"type": "work.result", "text": result}),
                ),
                // One ledger row per model call (§7 call granularity) plus
                // the transcript row the work transcript view reads (S4).
                RuntimeEvent::Usage {
                    input_tokens,
                    output_tokens,
                } => {
                    {
                        let mut total = usage_total.lock().unwrap();
                        total.input_tokens += input_tokens;
                        total.output_tokens += output_tokens;
                    }
                    if let Err(error) = state.store.insert_usage(&UsageEntry {
                        id: None,
                        bot: bot.clone(),
                        work: Some(work.clone()),
                        input_tokens: *input_tokens,
                        output_tokens: *output_tokens,
                        // strands exposes no cost; it stays 0 (S1).
                        cost_micros: 0,
                        at_secs: now,
                    }) {
                        tracing::error!("could not record the call usage: {error}");
                    }
                    persist(
                        &state,
                        &work,
                        now,
                        json!({"type": "usage", "input_tokens": input_tokens,
                               "output_tokens": output_tokens, "at": now}),
                    );
                }
                _ => {}
            }
        })
    };

    let questions: QuestionSink = {
        let state = Arc::clone(&state);
        let bot = bot.id.clone();
        let work = work.id.clone();
        let sender = decisions_tx.clone();
        Arc::new(move |question: Question| {
            let now = (state.clock)();
            let id = state.next_question_id();
            let question = Question {
                id: chepi_core::ids::QuestionId::new(id.clone()),
                bot: bot.clone(),
                work: Some(work.clone()),
                tool: question.tool.clone(),
                prompt: question.prompt.clone(),
                input: question.input.clone(),
                decision: None,
            };
            if let Err(error) = state.store.insert_question(&question, now) {
                // The question cannot be answered by anyone if it was
                // never persisted: registering a pending decision and
                // broadcasting it would wedge the loop forever on a
                // question the API 404s. Deny instead so the loop keeps
                // moving and the run finishes.
                tracing::error!(
                    "could not persist question {id}: {error}; denying the tool call to keep the loop moving"
                );
                let _ = sender.send(Decision::Deny);
                return;
            }
            state.decisions.lock().unwrap().insert(
                chepi_core::ids::QuestionId::new(id.clone()),
                crate::state::PendingDecision {
                    work: work.clone(),
                    sender: sender.clone(),
                },
            );
            persist_and_send(
                &state,
                &work,
                now,
                "question.created",
                json!({
                    "bot_id": bot.as_str(),
                    "work_id": work.as_str(),
                    "question": {
                        "id": id,
                        "bot_id": bot.as_str(),
                        "kind": question.tool,
                        "title": question.prompt,
                        // The serialized tool input the card renders (§9).
                        "command": question.input,
                    }
                }),
            );
        })
    };

    let audit: AuditSink = {
        let state = Arc::clone(&state);
        let bot = bot.id.clone();
        Arc::new(move |entry: AuditEntry| {
            let record = AuditRecord {
                id: None,
                at_secs: entry.at_secs,
                bot: bot.clone(),
                what: entry.what,
                computer: entry.computer,
                outcome: entry.outcome,
            };
            if let Err(error) = state.store.insert_audit(&record) {
                tracing::error!("could not write audit row: {error}");
            }
        })
    };

    let bus: BusSink = {
        let state = Arc::clone(&state);
        let sender = bot.id.clone();
        let bus_origin = origin.clone();
        Arc::new(move |request: BusRequest| {
            crate::bus::deliver(&state, &sender, request, &bus_origin)
        })
    };

    let computer = match (state.computers)(&bot) {
        Ok(computer) => computer,
        Err(reason) => {
            let usage = *usage_total.lock().unwrap();
            return fail_run(&state, &bot, &work, started, usage, reason, origin).await;
        }
    };
    let deps = RuntimeDeps {
        computer,
        events,
        audit,
        questions,
        decisions,
        now_secs: Arc::clone(&state.clock),
        model: Arc::clone(&state.models),
        bus,
        // A chat shares the bot's persistent session (§5, its mind); a
        // routine's work runs in its own session (the work's id) so it
        // never pollutes the conversation.
        session: Some(SessionPersistence {
            id: match &chat {
                Some(chat) => chat.id.as_str().to_string(),
                None => work.id.as_str().to_string(),
            },
            storage: Arc::clone(&state.storage),
        }),
    };
    let runtime = StrandsRuntime::new(bot.clone(), deps);
    let outcome = match runtime.execute(&work, &content).await {
        Ok(result) => result,
        Err(error) => {
            let usage = *usage_total.lock().unwrap();
            return fail_run(&state, &bot, &work, started, usage, error.message, origin).await;
        }
    };
    let usage = *usage_total.lock().unwrap();
    finish_run(&state, &bot, &work, &chat, started, usage, outcome, origin).await;
    Ok(streamed.lock().unwrap().clone())
}

/// The run failed: mark the work, close it on the wire, surface the
/// reason. The store rows that depend on the outcome are best-effort —
/// a store failure here is logged, not hidden.
async fn fail_run(
    state: &Arc<DaemonState>,
    bot: &Bot,
    work: &Work,
    started: u64,
    usage: Usage,
    reason: String,
    origin: RunOrigin,
) -> Result<String, String> {
    let now = (state.clock)();
    let text = format!("Run failed: {reason}");
    // One transaction (package 3 S3): the run row and the failed status
    // commit together; a store failure is logged, not hidden.
    if let Err(error) = state.store.fail_work_run(
        &RunRecord {
            id: None,
            bot: bot.id.clone(),
            work: Some(work.id.clone()),
            usage,
            started_at_secs: started,
            finished_at_secs: Some(now),
            origin: Some(origin.as_str().to_string()),
            model: bot.brain.as_ref().map(|brain| brain.model.clone()),
        },
        work,
        now,
    ) {
        tracing::error!("could not close the failed run: {error}");
    }
    let _ = state.store.append_transcript(
        &work.id,
        &json!({"type": "work.finished", "status": "failed", "text": text, "at": now}),
        now,
    );
    state
        .decisions
        .lock()
        .unwrap()
        .retain(|_, pending| pending.work != work.id);
    state.hub.send("work.finished", {
        let mut payload = work_payload(&origin, bot.id.as_str(), work.id.as_str());
        payload["result"] =
            json!({"text": text, "status": "failed", "usage": crate::dto::usage_json(&usage)});
        payload
    });
    send_bot_status(state, bot, now);
    Err(reason)
}

/// The run finished: ledger rows, timeline row, chat turn, statuses, SSE.
/// The parameter list mirrors `fail_run`'s: one struct here would be used by
/// exactly two call sites (see the package-3 refactor).
#[allow(clippy::too_many_arguments)]
async fn finish_run(
    state: &Arc<DaemonState>,
    bot: &Bot,
    work: &Work,
    chat: &Option<ChatSession>,
    started: u64,
    usage: Usage,
    result: String,
    origin: RunOrigin,
) {
    let now = (state.clock)();
    // The per-call rows are already in the ledger (the events sink); the
    // run row carries the accumulated total (§7, S1).
    //
    // One transaction (package 3 S3): the run row, the reply row, the
    // chat turn and the done status commit together; observers never see
    // a half-closed run.
    let message = MessageRecord {
        id: None,
        bot: bot.id.clone(),
        chat: chat.as_ref().map(|chat| chat.id.clone()),
        origin: origin.message_origin(),
        work: Some(work.id.clone()),
        role: MessageRole::Assistant,
        text: result.clone(),
        usage,
        at_secs: now,
    };
    // Only a chat turns the bot's persistent session; a routine's own
    // Work does not (§5 "a routine fires": own session).
    let turned_chat = chat.as_ref().map(|chat| {
        let mut turned = chat.clone();
        turned.turns += 1;
        turned
    });
    let closed = state.store.finish_work_run(
        &RunRecord {
            id: None,
            bot: bot.id.clone(),
            work: Some(work.id.clone()),
            usage,
            started_at_secs: started,
            finished_at_secs: Some(now),
            origin: Some(origin.as_str().to_string()),
            model: bot.brain.as_ref().map(|brain| brain.model.clone()),
        },
        &message,
        turned_chat.as_ref(),
        now,
    );
    let message_id = closed.map(|id| id.to_string()).unwrap_or_else(|error| {
        tracing::error!("could not close the finished run: {error}");
        String::new()
    });
    let _ = state.store.append_transcript(
        &work.id,
        &json!({"type": "work.finished", "status": "done", "text": result, "at": now}),
        now,
    );

    state.hub.send(
        "message.done",
        json!({
            "bot_id": bot.id.as_str(),
            "work_id": work.id.as_str(),
            "message": {"id": message_id, "content": result, "role": "assistant"},
        }),
    );
    state.hub.send("work.finished", {
        let mut payload = work_payload(&origin, bot.id.as_str(), work.id.as_str());
        payload["result"] =
            json!({"text": result, "status": "done", "usage": crate::dto::usage_json(&usage)});
        payload
    });
    send_usage_updated(state, now);
    send_bot_status(state, bot, now);
    state
        .decisions
        .lock()
        .unwrap()
        .retain(|_, pending| pending.work != work.id);
}

/// The post-answer event: today's totals after a run (§9 usage.updated).
pub fn send_usage_updated(state: &Arc<DaemonState>, now: u64) {
    let (from, to) = crate::dto::today_window(now);
    match (
        state.store.usage_totals(None, Some(from), Some(to)),
        state.store.list_usage(None, Some(from), Some(to)),
        state.store.run_counts(None, Some(from), Some(to)),
    ) {
        (Ok(totals), Ok(entries), Ok(run_counts)) => state.hub.send(
            "usage.updated",
            json!({"usage": crate::dto::usage_today_json(&totals, &entries, &run_counts, false)}),
        ),
        (error, _, _) => {
            tracing::error!("could not aggregate usage: {:?}", error.err());
        }
    }
}

/// The rail dot: derived from `enabled` plus the still-running works.
pub fn send_bot_status(state: &Arc<DaemonState>, bot: &Bot, now: u64) {
    let status = match state.store.running_works() {
        Ok(works) => bot.status(&works),
        Err(_) => {
            if bot.enabled {
                chepi_core::domain::BotStatus::Idle
            } else {
                chepi_core::domain::BotStatus::Off
            }
        }
    };
    let _ = now;
    let status_str = match status {
        chepi_core::domain::BotStatus::Off => "off",
        chepi_core::domain::BotStatus::Idle => "idle",
        chepi_core::domain::BotStatus::Running => "running",
    };
    state.hub.send(
        "bot.status",
        json!({"id": bot.id.as_str(), "enabled": bot.enabled, "status": status_str}),
    );
}

/// Answers a question: persists the decision, tells the wire, resumes the
/// paused loop. Returns whether a live loop was resumed.
pub fn answer_question(
    state: &Arc<DaemonState>,
    question_id: &str,
    decision: Decision,
) -> Result<bool, ApiError> {
    let now = (state.clock)();
    let record = state
        .store
        .get_question(&chepi_core::ids::QuestionId::new(question_id))?
        .ok_or_else(|| ApiError::not_found(format!("no question \"{question_id}\"")))?;
    if record.question.decision.is_some() {
        return Err(ApiError::conflict(format!(
            "question \"{question_id}\" is already answered"
        )));
    }
    state.store.answer_question(
        &chepi_core::ids::QuestionId::new(question_id),
        decision,
        now,
    )?;
    // "Always allow for this bot" maps to HITL trust (design §6): the bot
    // now trusts that tool — its binding policy becomes `auto`, persisted
    // so later runs (and bot settings) see it. AllowOnce and Deny leave
    // the policy untouched.
    if decision == Decision::AllowAlways
        && let Err(error) = persist_tool_trust(state, &record.question.bot, &record.question.tool)
    {
        // Best-effort: the loop still resumes on the decision.
        tracing::error!(
            "could not persist the tool trust for bot {}: {error}",
            record.question.bot.as_str()
        );
    }
    state.hub.send(
        "question.answered",
        json!({
            "id": question_id,
            "bot_id": record.question.bot.as_str(),
            "decision": decision_str(decision),
        }),
    );
    // Remove first so a duplicate answer cannot send twice, then resume
    // the paused loop through its channel.
    let resumed = state
        .decisions
        .lock()
        .unwrap()
        .remove(&chepi_core::ids::QuestionId::new(question_id));
    if let Some(pending) = &resumed {
        let _ = pending.sender.send(decision);
    }
    Ok(resumed.is_some())
}

fn decision_str(decision: Decision) -> &'static str {
    match decision {
        Decision::AllowOnce => "allow_once",
        Decision::AllowAlways => "always",
        Decision::Deny => "deny",
    }
}

/// "Always allow for this bot": the question's tool becomes `auto` on the
/// bot's binding and the bot is persisted. A missing bot (deleted since)
/// or a tool with no binding changes nothing.
fn persist_tool_trust(
    state: &Arc<DaemonState>,
    bot_id: &BotId,
    tool: &str,
) -> Result<(), chepi_store::StoreError> {
    let mut bot = match state.store.get_bot(bot_id)? {
        Some(bot) => bot,
        None => return Ok(()),
    };
    for binding in &mut bot.tools {
        if binding.tool == tool && binding.policy != chepi_core::domain::PermissionPolicy::Auto {
            binding.policy = chepi_core::domain::PermissionPolicy::Auto;
            return state.store.put_bot(&bot, (state.clock)());
        }
    }
    Ok(())
}

/// Writes the event to the transcript and the hub (the two consumers of
/// every runtime event).
fn persist_and_send(
    state: &Arc<DaemonState>,
    work: &WorkId,
    now: u64,
    kind: &str,
    payload: serde_json::Value,
) {
    persist(state, work, now, {
        let mut value = payload.clone();
        value
            .as_object_mut()
            .map(|object| object.insert("type".to_string(), json!(kind)));
        value
    });
    state.hub.send(kind, payload);
}

fn persist(state: &Arc<DaemonState>, work: &WorkId, now: u64, value: serde_json::Value) {
    if let Err(error) = state.store.append_transcript(work, &value, now) {
        tracing::error!("could not append to the transcript: {error}");
    }
}

/// The error text for a run that panicked: the panic's message when it
/// is a string or Display-able payload, else a generic marker.
fn panic_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<String>() {
        format!("the run panicked: {text}")
    } else if let Some(text) = payload.downcast_ref::<&str>() {
        format!("the run panicked: {text}")
    } else {
        "the run panicked".to_string()
    }
}
