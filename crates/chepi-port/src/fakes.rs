//! Fakes for tests, living beside the ports. Deterministic, no IO, no
//! network: the runtime integration tests in later build steps run against
//! these.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use chepi_core::domain::{ToolBinding, Work, WorkStatus};
use chepi_core::ids::{BotId, WorkId};

use crate::computer::{Computer, ComputerError, ExecOutcome};
use crate::ingress::{Ingress, IngressError, WebhookEvent};
use crate::keys::{KeyError, KeySource};
use crate::provider::{Provider, ProviderError, ProviderMessage, ProviderReply};
use crate::runtime::{AgentRuntime, RuntimeError};
use crate::tools::{ToolDescriptor, ToolSource};

/// A scripted provider: pops one reply per call, in order; repeats the last
/// one once the script runs out; errors when there is no script at all.
#[derive(Debug, Default)]
pub struct FakeProvider {
    replies: Vec<String>,
    next: RefCell<usize>,
}

impl FakeProvider {
    pub fn new(replies: Vec<String>) -> Self {
        Self {
            replies,
            next: RefCell::new(0),
        }
    }

    pub fn with_reply(reply: impl Into<String>) -> Self {
        Self::new(vec![reply.into()])
    }
}

impl Provider for FakeProvider {
    fn complete(
        &self,
        _model: &str,
        _messages: &[ProviderMessage],
    ) -> Result<ProviderReply, ProviderError> {
        let mut next = self.next.borrow_mut();
        let reply = match self.replies.get(*next) {
            Some(reply) => {
                if *next + 1 < self.replies.len() {
                    *next += 1;
                }
                reply.clone()
            }
            // Script exhausted: repeat the last reply, if any.
            None if !self.replies.is_empty() => {
                self.replies[self.replies.len() - 1].clone()
            }
            None => {
                return Err(ProviderError {
                    message: "fake provider has no scripted reply".to_string(),
                })
            }
        };
        Ok(ProviderReply { text: reply })
    }
}

/// A runtime that immediately finishes the work with a canned result.
#[derive(Debug)]
pub struct FakeRuntime {
    result: String,
}

impl FakeRuntime {
    pub fn with_result(result: impl Into<String>) -> Self {
        Self {
            result: result.into(),
        }
    }
}

impl Default for FakeRuntime {
    fn default() -> Self {
        Self::with_result("done")
    }
}

impl AgentRuntime for FakeRuntime {
    fn execute(&self, work: &Work, _prompt: &str) -> Result<String, RuntimeError> {
        Ok(format!("{}: {}", work.id, self.result))
    }
}

/// A computer over an in-memory filesystem: records every command, serves
/// seeded files and accepts writes. Thread-safe: the agent loop shares the
/// computer across tasks.
#[derive(Debug)]
pub struct FakeComputer {
    files: Mutex<HashMap<String, String>>,
    commands: Mutex<Vec<Vec<String>>>,
    exec_outcome: ExecOutcome,
}

impl FakeComputer {
    pub fn new() -> Self {
        Self {
            files: Mutex::new(HashMap::new()),
            commands: Mutex::new(Vec::new()),
            exec_outcome: ExecOutcome {
                exit_code: 0,
                stdout: String::new(),
                stderr: String::new(),
            },
        }
    }

    /// The commands that were run, in order, for test assertions.
    pub fn commands(&self) -> Vec<Vec<String>> {
        self.commands.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Seed the in-memory filesystem (test setup, not the port).
    pub fn seed_file(&mut self, path: impl Into<String>, contents: impl Into<String>) {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.into(), contents.into());
    }

    /// Override the outcome every `exec` returns (default: exit 0).
    pub fn set_exec_outcome(&mut self, outcome: ExecOutcome) {
        self.exec_outcome = outcome;
    }
}

impl Default for FakeComputer {
    fn default() -> Self {
        Self::new()
    }
}

impl Computer for FakeComputer {
    fn exec(&self, command: &[String]) -> Result<ExecOutcome, ComputerError> {
        self.commands
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(command.to_vec());
        Ok(self.exec_outcome.clone())
    }

    fn read_file(&self, path: &str) -> Result<String, ComputerError> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            .cloned()
            .ok_or_else(|| ComputerError {
                message: format!("no such file: {path}"),
            })
    }

    fn write_file(&self, path: &str, contents: &str) -> Result<(), ComputerError> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_string(), contents.to_string());
        Ok(())
    }
}

/// An ingress that authenticates one token and turns any payload into an
/// event.
#[derive(Debug, Clone)]
pub struct FakeIngress {
    token: String,
}

impl FakeIngress {
    pub fn with_token(token: impl Into<String>) -> Self {
        Self { token: token.into() }
    }
}

impl Ingress for FakeIngress {
    fn receive(
        &self,
        source: &str,
        token: &str,
        payload: &[u8],
    ) -> Result<WebhookEvent, IngressError> {
        if token != self.token {
            return Err(IngressError {
                message: "invalid token".to_string(),
            });
        }
        Ok(WebhookEvent {
            source: source.to_string(),
            payload: String::from_utf8_lossy(payload).to_string(),
        })
    }
}

/// A tool source backed by a bot's tool bindings.
#[derive(Debug, Clone, Default)]
pub struct FakeToolSource {
    tools: Vec<ToolDescriptor>,
}

impl FakeToolSource {
    pub fn from_bindings(bindings: &[ToolBinding]) -> Self {
        Self {
            tools: bindings
                .iter()
                .map(|b| ToolDescriptor {
                    name: b.tool.clone(),
                    description: format!("fake tool {}", b.tool),
                })
                .collect(),
        }
    }
}

impl ToolSource for FakeToolSource {
    fn tools(&self) -> Vec<ToolDescriptor> {
        self.tools.clone()
    }
}

/// An in-memory key source: seeded keys, recorded writes. `Debug` output
/// never carries a key.
#[derive(Default)]
pub struct FakeKeySource {
    keys: Mutex<HashMap<(String, String), String>>,
}

impl FakeKeySource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seeds one key (test setup, not the port).
    pub fn with_key(self, service: &str, account: &str, key: &str) -> Self {
        self.keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (service.to_string(), account.to_string()),
                key.to_string(),
            );
        self
    }

    /// The key currently stored, for test assertions.
    pub fn stored(&self, service: &str, account: &str) -> Option<String> {
        self.keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(service.to_string(), account.to_string()))
            .cloned()
    }
}

impl fmt::Debug for FakeKeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FakeKeySource(<redacted>)")
    }
}

impl KeySource for FakeKeySource {
    fn get(&self, service: &str, account: &str) -> Result<String, KeyError> {
        self.keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(service.to_string(), account.to_string()))
            .cloned()
            .ok_or_else(|| KeyError {
                message: format!("no key for \"{service}\"/\"{account}\""),
            })
    }

    fn set(&self, service: &str, account: &str, key: &str) -> Result<(), KeyError> {
        self.keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (service.to_string(), account.to_string()),
                key.to_string(),
            );
        Ok(())
    }
}

/// Convenience: a running work for tests.
pub fn running_work(id: &str, bot: &str) -> Work {
    Work {
        id: WorkId::new(id),
        bot: BotId::new(bot),
        status: WorkStatus::Running,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Role;
    use chepi_core::domain::PermissionPolicy;

    fn drive_provider(p: &dyn Provider) -> Result<String, ProviderError> {
        let messages = [ProviderMessage {
            role: Role::User,
            text: "hello".to_string(),
        }];
        p.complete("model-x", &messages).map(|r| r.text)
    }

    #[test]
    fn fake_key_source_round_trips_keys() {
        let source = FakeKeySource::new().with_key("openrouter", "default", "sk-or-test");
        let source: &dyn KeySource = &source;
        assert_eq!(source.get("openrouter", "default").unwrap(), "sk-or-test");
        source.set("anthropic", "default", "sk-ant-test").unwrap();
        assert_eq!(source.get("anthropic", "default").unwrap(), "sk-ant-test");
    }

    #[test]
    fn fake_key_source_reports_missing_keys() {
        let source = FakeKeySource::new();
        let error = source.get("openrouter", "default").unwrap_err();
        assert!(error.message.contains("no key for"), "{}", error.message);
    }

    #[test]
    fn fake_key_source_debug_never_carries_a_key() {
        let source = FakeKeySource::new().with_key("openrouter", "default", "sk-or-very-secret");
        assert!(!format!("{source:?}").contains("sk-or-very-secret"));
    }

    #[test]
    fn fake_provider_returns_scripted_replies_in_order() {
        let fake = FakeProvider::new(vec!["one".to_string(), "two".to_string()]);
        assert_eq!(drive_provider(&fake).unwrap(), "one");
        assert_eq!(drive_provider(&fake).unwrap(), "two");
        // Exhausted script repeats the last reply.
        assert_eq!(drive_provider(&fake).unwrap(), "two");
    }

    #[test]
    fn fake_provider_without_a_script_errors() {
        let fake = FakeProvider::default();
        assert!(drive_provider(&fake).is_err());
    }

    #[test]
    fn fake_runtime_finishes_the_work() {
        let runtime = FakeRuntime::with_result("ok");
        let result = runtime
            .execute(&running_work("w1", "b1"), "prompt")
            .unwrap();
        assert_eq!(result, "w1: ok");
    }

    #[test]
    fn fake_computer_records_commands_and_serves_files() {
        let mut fake = FakeComputer::new();
        fake.seed_file("notes.md", "# notes");
        fake.set_exec_outcome(ExecOutcome {
            exit_code: 3,
            stdout: "out".to_string(),
            stderr: "err".to_string(),
        });

        let computer: &dyn Computer = &fake;
        assert_eq!(computer.read_file("notes.md").unwrap(), "# notes");
        assert!(computer.read_file("missing.md").is_err());
        computer
            .write_file("out.md", "written")
            .expect("fake write works");
        assert_eq!(computer.read_file("out.md").unwrap(), "written");

        let outcome = computer.exec(&["ls".to_string(), "-l".to_string()]).unwrap();
        assert_eq!(outcome.exit_code, 3);
        assert_eq!(fake.commands(), vec![vec!["ls".to_string(), "-l".to_string()]]);
    }

    #[test]
    fn fake_ingress_authenticates_the_token() {
        let ingress = FakeIngress::with_token("secret");
        let event = ingress
            .receive("github", "secret", b"payload")
            .unwrap();
        assert_eq!(event.source, "github");
        assert_eq!(event.payload, "payload");
        assert!(ingress.receive("github", "wrong", b"payload").is_err());
    }

    #[test]
    fn fake_tool_source_lists_bound_tools() {
        let bindings = [
            ToolBinding {
                tool: "fs".to_string(),
                policy: PermissionPolicy::Auto,
            },
            ToolBinding {
                tool: "exec".to_string(),
                policy: PermissionPolicy::Deny,
            },
        ];
        let source = FakeToolSource::from_bindings(&bindings);
        let names: Vec<String> = source
            .tools()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, vec!["fs".to_string(), "exec".to_string()]);
    }
}
