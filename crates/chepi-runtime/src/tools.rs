//! chepi tools (fs read/write/list, exec) bound to the `Computer` port
//! (design §6 tools.rs): tools never execute directly on the host — they go
//! through the bot's computer, whatever it is (local dir, container, devbox).

use std::sync::Arc;

use strands::{ToolError, tools};

use chepi_port::computer::{Computer, ExecOutcome};

/// Tools that execute through the bot's `Computer` port.
pub struct ComputerTools {
    computer: Arc<dyn Computer>,
}

impl ComputerTools {
    pub fn new(computer: Arc<dyn Computer>) -> Self {
        Self { computer }
    }

    fn exec_on_computer(&self, command: &[String]) -> Result<ExecOutcome, ToolError> {
        self.computer
            .exec(command)
            .map_err(|error| ToolError::msg(&error.message))
    }
}

/// The chepi v1 core tool family (design §6).
#[tools]
impl ComputerTools {
    /// Read a text file from the bot's computer.
    #[tool]
    pub async fn fs_read(&self, path: String) -> Result<String, ToolError> {
        self.computer
            .read_file(&path)
            .map_err(|error| ToolError::msg(&error.message))
    }

    /// Write a text file on the bot's computer.
    #[tool]
    pub async fn fs_write(&self, path: String, contents: String) -> Result<String, ToolError> {
        self.computer
            .write_file(&path, &contents)
            .map_err(|error| ToolError::msg(&error.message))?;
        Ok(format!("wrote {path}"))
    }

    /// List a directory of the bot's computer.
    #[tool]
    pub async fn fs_list(&self, path: String) -> Result<String, ToolError> {
        let outcome = self.exec_on_computer(&["ls".to_string(), "-1".to_string(), path])?;
        text_outcome(outcome)
    }

    /// Run a command on the bot's computer.
    #[tool]
    pub async fn exec(&self, command: Vec<String>) -> Result<String, ToolError> {
        let outcome = self.exec_on_computer(&command)?;
        text_outcome(outcome)
    }
}

/// The tool text for a command outcome: the output on success, the exit
/// code and both streams on failure.
fn text_outcome(outcome: ExecOutcome) -> Result<String, ToolError> {
    if outcome.exit_code == 0 {
        Ok(outcome.stdout)
    } else {
        Ok(format!(
            "exit code {}\nstdout: {}\nstderr: {}",
            outcome.exit_code, outcome.stdout, outcome.stderr
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures::StreamExt;
    use serde_json::json;
    use strands::tools::{Tool, ToolOutcome, ToolStreamItem};
    use strands::types::{ToolResultBlock, ToolResultContent};
    use strands::testing::tool_context;
    use strands::ToolUse;

    use chepi_port::computer::ExecOutcome;
    use chepi_port::fakes::FakeComputer;

    use super::*;

    /// Drains a tool run and returns its result block.
    async fn run(tool: impl Tool, input: serde_json::Value) -> ToolResultBlock {
        let tool_use = ToolUse::new(tool.name(), "t-1", input);
        let mut stream = tool.stream(tool_context(tool_use));
        let mut outcome = None;
        while let Some(item) = stream.next().await {
            if let ToolStreamItem::Outcome(out) = item {
                outcome = Some(out);
            }
        }
        match outcome.expect("tool outcome") {
            ToolOutcome::Result(result) => result,
            other => panic!("unexpected tool outcome: {other:?}"),
        }
    }

    fn result_text(result: &ToolResultBlock) -> String {
        assert_eq!(result.status, strands::types::ToolResultStatus::Success);
        match &result.content[0] {
            ToolResultContent::Text(text) => text.text.clone(),
            other => panic!("unexpected content: {other:?}"),
        }
    }

    #[tokio::test]
    async fn tool_names_are_stable() {
        let tools = Arc::new(ComputerTools::new(Arc::new(FakeComputer::new())));
        let names: Vec<String> = tools
            .tools()
            .into_iter()
            .map(|source| {
                let tool = match source {
                    strands::ToolSource::Tool(tool) => tool,
                    other => panic!("unexpected source: {other:?}"),
                };
                tool.name().to_string()
            })
            .collect();
        assert_eq!(names, vec!["fs_read", "fs_write", "fs_list", "exec"]);
    }

    #[tokio::test]
    async fn fs_read_serves_the_computer_not_the_host() {
        let mut fake = FakeComputer::new();
        fake.seed_file("notes.md", "# notes");
        let tools = Arc::new(ComputerTools::new(Arc::new(fake)));
        let result = run(tools.fs_read_tool(), json!({"path": "notes.md"})).await;
        assert_eq!(result_text(&result), "# notes");
    }

    #[tokio::test]
    async fn fs_write_writes_through_the_computer() {
        let tools = Arc::new(ComputerTools::new(Arc::new(FakeComputer::new())));
        // Keep a view of the computer to check what landed.
        let computer = tools.computer.clone();
        let result = run(
            tools.fs_write_tool(),
            json!({"path": "out.md", "contents": "written"}),
        )
        .await;
        assert_eq!(result_text(&result), "wrote out.md");
        assert_eq!(computer.read_file("out.md").unwrap(), "written");
    }

    #[tokio::test]
    async fn fs_list_runs_on_the_computer() {
        let mut fake = FakeComputer::new();
        fake.set_exec_outcome(ExecOutcome {
            exit_code: 0,
            stdout: "a.md\nb.md\n".to_string(),
            stderr: String::new(),
        });
        let fake = Arc::new(fake);
        let tools = Arc::new(ComputerTools::new(fake.clone()));
        let result = run(tools.fs_list_tool(), json!({"path": "work"})).await;
        assert_eq!(result_text(&result), "a.md\nb.md\n");
        assert_eq!(
            fake.commands(),
            vec![vec!["ls".to_string(), "-1".to_string(), "work".to_string()]]
        );
    }

    #[tokio::test]
    async fn exec_runs_on_the_computer_and_reports_the_outcome() {
        let mut fake = FakeComputer::new();
        fake.set_exec_outcome(ExecOutcome {
            exit_code: 3,
            stdout: "out".to_string(),
            stderr: "err".to_string(),
        });
        let fake = Arc::new(fake);
        let tools = Arc::new(ComputerTools::new(fake.clone()));
        let result = run(
            tools.exec_tool(),
            json!({"command": ["echo", "hi"]}),
        )
        .await;
        let text = result_text(&result);
        assert!(text.contains("exit code 3"), "text: {text}");
        assert!(text.contains("stdout: out"), "text: {text}");
        assert!(text.contains("stderr: err"), "text: {text}");
        assert_eq!(
            fake.commands(),
            vec![vec!["echo".to_string(), "hi".to_string()]]
        );
    }

    #[tokio::test]
    async fn a_computer_failure_is_a_tool_error() {
        let tools = Arc::new(ComputerTools::new(Arc::new(FakeComputer::new())));
        let result = run(tools.fs_read_tool(), json!({"path": "missing.md"})).await;
        assert_eq!(result.status, strands::types::ToolResultStatus::Error);
        match &result.content[0] {
            ToolResultContent::Text(text) => {
                assert!(text.text.contains("no such file"), "text: {}", text.text)
            }
            other => panic!("unexpected content: {other:?}"),
        }
    }
}
