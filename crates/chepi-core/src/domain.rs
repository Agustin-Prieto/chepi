//! Domain types: bots, catervas, brains, provider connections, computers,
//! tools, triggers, sessions, works, questions, usage and audit. Pure data
//! and derived status only — no IO, no clocks (times are passed in as
//! parameters).

use std::path::PathBuf;

use crate::ids::{
    BotId, CatervaId, ChatSessionId, ConnectionId, QuestionId, RoutineId, WorkId,
};

/// A personal agent: persona + brain + runtime + computer + tools + peers.
/// (`Eq` was dropped when brains gained float params — `PartialEq` still
/// compares them exactly.)
#[derive(Debug, Clone, PartialEq)]
pub struct Bot {
    pub id: BotId,
    pub name: String,
    /// Rail dot color (a CSS color string, presentation only).
    pub color: String,
    /// What the bot is for; becomes part of its system prompt (≤ 8192 bytes).
    pub instructions: String,
    /// Checked by the core guards; an off bot never runs anything.
    pub enabled: bool,
    pub brain: Option<Brain>,
    pub runtime: RuntimeKind,
    pub computer: Option<ComputerSpec>,
    pub tools: Vec<ToolBinding>,
}

impl Bot {
    /// Status derived from `enabled` plus the works currently in progress.
    /// `running` is never stored.
    pub fn status(&self, works: &[Work]) -> BotStatus {
        let running = works
            .iter()
            .any(|w| w.bot == self.id && w.status == WorkStatus::Running);
        BotStatus::derive(self.enabled, running)
    }
}

/// `enabled`/off plus `running` (a work in progress now) — drives the rail
/// dot and pulse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotStatus {
    /// Disabled: grey dot, never runs.
    Off,
    /// Enabled, no work in progress: green dot.
    Idle,
    /// Enabled with at least one work in progress: violet pulse.
    Running,
}

impl BotStatus {
    pub fn derive(enabled: bool, running: bool) -> Self {
        if !enabled {
            BotStatus::Off
        } else if running {
            BotStatus::Running
        } else {
            BotStatus::Idle
        }
    }
}

/// The bot's brain: a provider connection + a model.
#[derive(Debug, Clone, PartialEq)]
pub struct Brain {
    pub connection: ConnectionId,
    pub model: String,
    /// Generation params the brain pins on the model (design §6: the brain
    /// decides the model). Credential-free; no credential ever lives here.
    pub params: BrainParams,
}

/// Which provider a connection talks to (design §8). Never carries a
/// credential: keys are read through the `KeySource` port at call time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionKind {
    /// openrouter.ai, over the OpenAI Chat Completions protocol.
    OpenRouter,
    /// Any OpenAI-compatible endpoint at `base_url` (Nan, if it is one,
    /// enters here with zero new code).
    OpenAiCompatible {
        base_url: String,
    },
    /// The Anthropic API.
    Anthropic,
    /// A provider no shipped adapter covers yet (Google, a runtime, …).
    Unmapped(String),
}

/// A stored provider connection (design §8): what it talks to and where
/// its credential lives. Never carries the credential itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderConnection {
    pub id: ConnectionId,
    pub kind: ConnectionKind,
    /// Human-facing name, shown in the model pickers.
    pub label: String,
    /// The account the credential is stored under (keychain or key file).
    pub account: String,
}

/// Generation params a brain pins on its model.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BrainParams {
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
}

/// Who runs the agent loop: chepi's own harness by default; delegation to an
/// external runtime is a per-bot, opt-in connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeKind {
    /// chepi's own harness (default).
    Chepi,
    /// Delegated to an external runtime connection (gentle relay, opencode, …).
    Delegated(ConnectionId),
}

/// Where tools execute: a local directory, a container, or a remote devbox.
/// Tools never execute directly; they always go through a `Computer` port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComputerSpec {
    /// A local directory on the daemon's machine.
    Local { path: PathBuf },
    /// A container image.
    Container { image: String },
    /// A remote devbox over SSH.
    Devbox { host: String },
}

/// Per-bot, per-tool permission policy for a tool the bot may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionPolicy {
    /// Run without asking.
    Auto,
    /// Suspend the loop, emit a Question, wait for the human's Decision.
    Ask,
    /// The tool is not available to this bot.
    Deny,
}

/// One tool enabled on a bot, with its permission policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolBinding {
    pub tool: String,
    pub policy: PermissionPolicy,
}

/// A group of bots: shared workspace, library, default peer graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caterva {
    pub id: CatervaId,
    pub name: String,
    /// Members of the group; also the default peer graph (they may talk).
    pub bot_ids: Vec<BotId>,
}

/// Every trigger becomes the same thing: a pipeline entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    /// A human message to a bot.
    Chat { bot: BotId, text: String },
    /// The scheduler fired a routine.
    RoutineFired { bot: BotId, routine: RoutineId },
    /// A bot-to-bot bus message (v2).
    BotMessage {
        from: BotId,
        to: BotId,
        text: String,
    },
    /// An external hook (v3).
    Webhook { source: String, payload: String },
    /// A Gmail/Telegram/… event (v3).
    ServiceEvent { service: String },
}

/// The bot's persistent conversation with the human («its mind»).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSession {
    pub id: ChatSessionId,
    pub bot: BotId,
    /// Turns so far in this thread; the bus guard counts them.
    pub turns: u32,
}

/// A job with its own session (fired by a routine, a bot message, a webhook).
/// Work results appear in the timeline as a projection, not as context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkStatus {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub id: WorkId,
    pub bot: BotId,
    pub status: WorkStatus,
}

/// A permission ask: the loop is paused until the human decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: QuestionId,
    pub bot: BotId,
    pub work: Option<WorkId>,
    /// The tool the question asks about.
    pub tool: String,
    pub prompt: String,
    /// The tool call's serialized input (the `Input:` line of the prompt),
    /// so permission cards can render the command (§9). `None` when the
    /// gate had no structured input.
    pub input: Option<String>,
    pub decision: Option<Decision>,
}

/// The human's answer to a permission question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    AllowOnce,
    AllowAlways,
    Deny,
}

/// Tokens and cost per run. Measured and displayed (Activity), never
/// auto-enforced — there is no spend guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Measured cost in millionths of a dollar (no float money).
    pub cost_micros: u64,
}

impl Usage {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }
}

/// The outcome of an audited tool execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOutcome {
    Ok,
    Error,
}

/// Every auto-approved tool execution is written to the audit log:
/// what, on which computer, outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// Unix seconds; passed in by the caller (the core has no clock).
    pub at_secs: u64,
    pub bot: BotId,
    /// What ran (the tool call summary).
    pub what: String,
    /// Which computer it ran on, when tools went through one.
    pub computer: Option<String>,
    pub outcome: AuditOutcome,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(id: &str, enabled: bool) -> Bot {
        Bot {
            id: BotId::new(id),
            name: "Engineer".to_string(),
            color: "#7c5cff".to_string(),
            instructions: String::new(),
            enabled,
            brain: None,
            runtime: RuntimeKind::Chepi,
            computer: None,
            tools: Vec::new(),
        }
    }

    fn work(bot: &str, status: WorkStatus) -> Work {
        Work {
            id: WorkId::new("w1"),
            bot: BotId::new(bot),
            status,
        }
    }

    #[test]
    fn disabled_bot_is_off_even_with_running_work() {
        let bot = bot("b1", false);
        assert_eq!(bot.status(&[]), BotStatus::Off);
        assert_eq!(
            bot.status(&[work("b1", WorkStatus::Running)]),
            BotStatus::Off
        );
    }

    #[test]
    fn enabled_bot_without_work_is_idle() {
        assert_eq!(bot("b1", true).status(&[]), BotStatus::Idle);
    }

    #[test]
    fn enabled_bot_with_a_work_in_progress_is_running() {
        assert_eq!(
            bot("b1", true).status(&[work("b1", WorkStatus::Running)]),
            BotStatus::Running
        );
    }

    #[test]
    fn only_this_bots_running_work_counts() {
        let bot = bot("b1", true);
        // Another bot's running work does not count.
        assert_eq!(
            bot.status(&[work("b2", WorkStatus::Running)]),
            BotStatus::Idle
        );
        // This bot's finished work does not count.
        assert_eq!(
            bot.status(&[work("b1", WorkStatus::Done)]),
            BotStatus::Idle
        );
    }

    #[test]
    fn status_derives_from_enabled_and_running_flags() {
        assert_eq!(BotStatus::derive(false, false), BotStatus::Off);
        assert_eq!(BotStatus::derive(false, true), BotStatus::Off);
        assert_eq!(BotStatus::derive(true, false), BotStatus::Idle);
        assert_eq!(BotStatus::derive(true, true), BotStatus::Running);
    }
}
