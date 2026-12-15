//! The audit hook (design §6 tools.rs / §4 rules): every tool execution is
//! written to the audit log — what ran, on which computer, with which
//! outcome — through an injected sink. Implemented as a strands hook on
//! `AfterToolCallEvent`, so it sees executions as they land, approved or
//! denied.

use strands::hooks::{AfterToolCallEvent, HookCleanup};
use strands::types::{JsonValue, ToolResultStatus};

use chepi_core::domain::{AuditEntry, AuditOutcome, Bot, ComputerSpec};

use crate::{AuditSink, Clock};

/// The audit log label of the computer a bot's tools run on.
pub fn computer_label(computer: &Option<ComputerSpec>) -> Option<String> {
    match computer {
        Some(ComputerSpec::Local { path }) => Some(format!("local:{}", path.display())),
        Some(ComputerSpec::Container { image }) => Some(format!("container:{image}")),
        Some(ComputerSpec::Devbox { host }) => Some(format!("devbox:{host}")),
        None => None,
    }
}

/// Installs the audit hook on an agent: every tool execution, whatever its
/// permission outcome, lands on `sink` as an [`AuditEntry`].
pub fn install(
    agent: &mut strands::Agent,
    bot: &Bot,
    now_secs: Clock,
    sink: AuditSink,
) -> HookCleanup {
    let bot_id = bot.id.clone();
    let computer = computer_label(&bot.computer);
    agent.add_hook(move |event: &mut AfterToolCallEvent| {
        let tool_use = event.tool_use();
        sink(AuditEntry {
            at_secs: (now_secs)(),
            bot: bot_id.clone(),
            what: format!("{} {}", tool_use.name, args_summary(&tool_use.input)),
            computer: computer.clone(),
            outcome: match event.result().status {
                ToolResultStatus::Success => AuditOutcome::Ok,
                // Unknown statuses are failures for the audit (fail closed).
                _ => AuditOutcome::Error,
            },
        });
    })
}

/// The tool input as bounded JSON: enough to know what ran, never unbounded.
/// Cuts at a character boundary: `String::truncate` would panic when the
/// limit splits a multi-byte UTF-8 character, and the audit hook runs on
/// every tool call.
pub fn args_summary(input: &JsonValue) -> String {
    let mut summary = serde_json::to_string(input).unwrap_or_else(|_| "<unserializable>".into());
    const LIMIT: usize = 200;
    if summary.len() > LIMIT {
        let mut end = LIMIT;
        while !summary.is_char_boundary(end) {
            end -= 1;
        }
        summary.truncate(end);
        summary.push('…');
    }
    summary
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use strands::types::{ContentBlock, ToolUseBlock};
    use strands::testing::MockModel;
    use strands::Agent;

    use chepi_core::domain::{AuditEntry, PermissionPolicy, ToolBinding};
    use chepi_core::ids::BotId;
    use chepi_port::computer::ExecOutcome;
    use chepi_port::fakes::FakeComputer;

    use super::*;

    fn bot(computer: Option<ComputerSpec>, tool: &str) -> Bot {
        Bot {
            id: BotId::new("b1"),
            name: "Engineer".to_string(),
            color: "#7c5cff".to_string(),
            instructions: "You run commands.".to_string(),
            enabled: true,
            brain: None,
            runtime: chepi_core::domain::RuntimeKind::Chepi,
            computer,
            tools: vec![ToolBinding {
                tool: tool.to_string(),
                policy: PermissionPolicy::Auto,
            }],
        }
    }

    /// An agent with the audit hook installed over `sink` and one tool.
    fn agent_for(
        tool: &str,
        tool_input: serde_json::Value,
        computer_spec: Option<ComputerSpec>,
        computer: Arc<FakeComputer>,
        sink: AuditSink,
    ) -> Agent {
        let tools = Arc::new(crate::tools::ComputerTools::new(computer.clone()));
        let source = match tool {
            "exec" => strands::ToolSource::from(tools.exec_tool()),
            "fs_read" => strands::ToolSource::from(tools.fs_read_tool()),
            other => panic!("unknown test tool: {other}"),
        };
        let mut agent = Agent::builder()
            .model(MockModel::from_turns([
                ContentBlock::ToolUse(ToolUseBlock::new(tool, "t-1", tool_input)),
                ContentBlock::text("done"),
            ]))
            .printer(false)
            .tools(vec![source])
            .build()
            .unwrap();
        install(&mut agent, &bot(computer_spec, tool), Arc::new(|| 42), sink);
        agent
    }

    #[tokio::test]
    async fn an_auto_approved_execution_is_recorded() {
        let mut computer = FakeComputer::new();
        computer.set_exec_outcome(ExecOutcome {
            exit_code: 0,
            stdout: "hi\n".to_string(),
            stderr: String::new(),
        });
        let entries = Arc::new(Mutex::new(Vec::<AuditEntry>::new()));
        let sink_entries = Arc::clone(&entries);
        let mut agent = agent_for(
            "exec",
            json!({"command": ["echo", "hi"]}),
            Some(ComputerSpec::Local {
                path: std::path::PathBuf::from("/bots/b1"),
            }),
            Arc::new(computer),
            Arc::new(move |entry| sink_entries.lock().unwrap().push(entry)),
        );
        assert_eq!(agent.invoke("run it").await.unwrap().to_string(), "done");

        let entries = entries.lock().unwrap().clone();
        assert_eq!(entries.len(), 1, "every execution is recorded: {entries:?}");
        let entry = &entries[0];
        assert_eq!(entry.bot, BotId::new("b1"));
        assert_eq!(entry.at_secs, 42);
        assert_eq!(entry.computer.as_deref(), Some("local:/bots/b1"));
        assert_eq!(entry.outcome, AuditOutcome::Ok);
        assert!(entry.what.starts_with("exec "), "what: {}", entry.what);
        assert!(entry.what.contains("\"command\""), "what: {}", entry.what);
    }

    #[tokio::test]
    async fn a_failed_execution_is_recorded_as_an_error() {
        let entries = Arc::new(Mutex::new(Vec::<AuditEntry>::new()));
        let sink_entries = Arc::clone(&entries);
        let mut agent = agent_for(
            "fs_read",
            json!({"path": "missing.md"}),
            None,
            Arc::new(FakeComputer::new()),
            Arc::new(move |entry| sink_entries.lock().unwrap().push(entry)),
        );
        assert_eq!(agent.invoke("read it").await.unwrap().to_string(), "done");

        let entries = entries.lock().unwrap().clone();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].outcome, AuditOutcome::Error);
        assert!(entries[0].what.starts_with("fs_read "));
        assert_eq!(entries[0].computer, None);
    }

    #[test]
    fn computer_labels_cover_all_specs() {
        assert_eq!(
            computer_label(&Some(ComputerSpec::Local {
                path: std::path::PathBuf::from("/bots/b1")
            })),
            Some("local:/bots/b1".to_string())
        );
        assert_eq!(
            computer_label(&Some(ComputerSpec::Container {
                image: "rust:1".to_string()
            })),
            Some("container:rust:1".to_string())
        );
        assert_eq!(
            computer_label(&Some(ComputerSpec::Devbox {
                host: "devbox.local".to_string()
            })),
            Some("devbox:devbox.local".to_string())
        );
        assert_eq!(computer_label(&None), None);
    }

    #[test]
    fn args_summary_is_bounded() {
        let long = "x".repeat(300);
        let input = json!({"command": ["echo", long]});
        let summary = args_summary(&input);
        assert!(summary.chars().count() <= 201, "len: {}", summary.len());
        assert!(summary.ends_with('…'));
        assert_eq!(args_summary(&json!({"a": 1})), r#"{"a":1}"#);
    }

    #[test]
    fn args_summary_never_splits_a_multibyte_character() {
        // R4-1: a summary cut at a fixed byte offset can land inside a
        // multi-byte UTF-8 character and panic; the cut must move back to a
        // character boundary.
        let input = json!({"text": "é".repeat(200)});
        let summary = args_summary(&input);
        assert!(summary.chars().count() <= 201);
        assert!(summary.ends_with('…'));
        // The emoji case: 4-byte characters at the boundary.
        let input = json!({"text": "🎉".repeat(200)});
        let summary = args_summary(&input);
        assert!(summary.chars().count() <= 201);
        assert!(summary.ends_with('…'));
    }
}
