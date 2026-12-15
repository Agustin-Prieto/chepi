# strands-runtime — chepi build-order step 2 (bindings over Strands)

Design source: `design.md` §6 (bindings over strands), §7 (persistence),
§10 step 2 and test strategy. Spike evidence: branch `spike/strands-runtime`
(HITL → Question/Decision, custom `Model`, OpenRouter via `openai` feature).
Branch: `feat/strands-runtime` (from `feat/workspace-skeleton`).

## Specs

### S1 — Step 2 delivers deterministic tests through the bindings
> | 2 | chepi-runtime bindings over strands: Bot → Agent, permissions → HITL
> Question/Decision, tools over Computer::Local, session seam |
> deterministic tests with strands::testing::MockModel, no LLM |

`cargo test --workspace` passes with integration tests in `chepi-runtime`
that run a Bot end-to-end against `MockModel` — no network, no LLM.

### S2 — Bot → Agent mapping
> ├── engine.rs      Bot → strands::Agent: system prompt from persona +
> │                    instructions, enabled tools, per-tool permission policy.

`engine.rs` builds a `strands::Agent` from a `Bot`: system prompt assembled
from persona + instructions, only the bot's enabled tools, model from its
brain (`RuntimeKind::Chepi` only in this step).

### S3 — Permissions map to HITL Question/Decision
> ├── permissions.rs  chepi auto|ask|deny → strands InterventionHandler:
> │                    auto → proceed, deny → deny, ask → HumanInTheLoop
> │                    confirm; the ask callback enqueues the chepi Question
> │                    and suspends until the Decision arrives (SSE → API).

`auto` runs, `deny` is blocked with a reason the model sees, `ask` emits a
Question (id, prompt, tool) and the loop stays suspended until a Decision
arrives on a channel; deny/allow both resume the loop.

### S4 — Tools execute through the Computer port
> - Tools **never execute directly**: they go through `Computer`. Strands'
>   sandbox seam is bound per bot to its computer; the loop does not know
>   whether it is a local dir, a container or a devbox.

Every chepi tool wraps the `Computer` port (v1: `ComputerSpec::Local`);
the spike's host-side execution is not used.

### S5 — Auto-approved executions go to the audit log
> - Every auto-approved tool execution is written to the **audit log** (what,
>   on which computer, outcome). Implemented as a Strands hook.

A Strands hook records every tool call (tool, args summary, computer,
outcome) as an `AuditEntry` through an injected sink; auto-approved
executions are recorded unconditionally.

### S6 — Session seam
> ├── session.rs     ChatSession/Work history → strands SessionManager over
> │                    our Storage (chepi-store); conversation/context
> │                    managers map to compaction.

Sessions persist through an in-memory `Storage` implementation of the
port (`chepi-store` lands in step 6+; the seam is proven now).

### S7 — Stream mapping
> └── stream.rs      strands AgentStreamEvent → chepi SSE events
>                     (message.delta, tool.started, …).

`AgentStreamEvent`s map to the chepi event enum (`message.delta`,
`tool.started`, `tool.finished`, `question.created`, `work.finished`);
the mapping is testable without SSE (a `Vec<Event>` sink).

## Tasks

- [x] T1 — S2 — engine.rs: Bot → Agent builder (persona+instructions prompt,
  enabled tools, MockModel seam) with tests — 6088452
- [x] T2 — S4 — tools.rs: chepi tools (fs read/write/list, exec) bound to the
  Computer port with tests against FakeComputer — 6088452
- [x] T3 — S3 — permissions.rs: auto/ask/deny → InterventionHandler with
  Question/Decision channel tests — 6088452
- [x] T4 — S5 — audit hook: tool calls → AuditEntry sink, with tests — 6088452
- [x] T5 — S7 — stream.rs: AgentStreamEvent → chepi events, with tests — 6088452
- [x] T6 — S6 — session.rs: SessionManager over an in-memory Storage, with
  resume tests — 6088452
- [x] T7 — S1 — end-to-end integration test: MockModel script → Question →
  Decision → tool over Computer::Local → result + audit + events — 6088452

## Log

- L1 (user, verbatim): «dale» (approving the proposal to update design.md and
  start the new step 2 as bindings over strands).
- L2 (decision): design.md §6/§10 rewritten in commit fc61c1f on
  `spike/strands-runtime`; strands 0.1 pinned as the engine, 0.x churn
  accepted (design.md §6 "Dependency risk accepted").
- L3 (feature branch): `feat/strands-runtime` off `feat/workspace-skeleton`.
- L4 (evidence): worker `mxotsn49-3-p5n5` implemented T1–T7; parent re-ran
  `cargo test --workspace`: chepi-core 18, chepi-port 7, chepi-runtime 31+1,
  0 failed, 0 warnings. Scratch dirs from the worker (/tmp/chepi-runtime-green,
  /tmp/hookcheck) deleted by the parent.
- L5 (commits): 1cbb868 core/port seams (Bot.instructions, Question.tool,
  Computer: Send+Sync, FakeComputer Mutex internals, events::RuntimeEvent);
  6088452 chepi-runtime bindings (engine/tools/permissions/audit/stream/session
  + e2e).
- L6 (decision): `chepi_port::AgentRuntime` is deliberately NOT implemented —
  the sync port cannot express an async loop that suspends on a Question;
  entry point is the `StrandsRuntime` builder. The daemon step must either use
  it directly or grow an async port shape.
- L7 (flag): deny-bound tools stay registered and are blocked by the gate with
  a model-visible reason; core `PermissionPolicy::Deny` doc reads stricter
  ("not available"). Owner may later prefer registry-exclusion; current
  behavior is tested and pinned.
