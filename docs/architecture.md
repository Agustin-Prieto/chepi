# chepi — architecture diagrams

These diagrams are Mermaid blocks: gentle-shell-gpui renders them as SVG in
the Markdown preview (via its `merman` diagram renderer), and any Mermaid
viewer (GitHub, VS Code, mermaid.live) renders them too.

## 1. Crates and layers

```mermaid
flowchart TB
  subgraph UI["chepi-daemon/ui — Svelte 5 + Vite (static, served at /)"]
    Rail
    Chat["ChatScreen + Timeline"]
    Cards["ToolCard · QuestionCard · WorkCard"]
    Screens["BotSettings · ModelPicker · CreateBot · Activity · Transcript · Connections"]
  end

  subgraph Daemon["chepi-daemon — axum binary"]
    Auth["auth (Bearer; ?token= on SSE)"]
    Routes["routes: REST + SSE"]
    Hub["hub (tokio broadcast)"]
    ChatRun["chat.rs: start_work_run(origin)"]
    Bus["bus.rs: deliver (guards)"]
    Sched["scheduler.rs: tick 15s"]
    Sweep["sweep.rs: stale Running works"]
    State["state.rs: DaemonState + builder"]
    Storage["storage.rs: StoreStorage (strands Storage)"]
    LocalC["computer.rs: LocalComputer/NullComputer"]
  end

  subgraph Runtime["chepi-runtime (bindings over strands 0.1)"]
    Engine["engine.rs: Bot → Agent (model, tools, gate, session, compaction)"]
    Perm["permissions.rs: auto|ask|deny → Question/Decision"]
    Tools["tools.rs: fs_read/fs_write/fs_list/exec/send_to_bot"]
    Audit["audit.rs: hook → AuditEntry"]
    Stream["stream.rs: AgentStreamEvent → RuntimeEvent"]
    Session["session.rs: SessionManager + compaction"]
  end

  subgraph Adapters["adapters"]
    Provider["chepi-provider: ProviderModels → strands Model"]
    Store["chepi-store: SQLite WAL, migrations 0001..0005, repos, transcripts JSONL"]
  end

  subgraph Ports["chepi-port — traits + fakes"]
    PT["Provider · AgentRuntime · Computer · Ingress · ToolSource · KeySource"]
    EV["RuntimeEvent"]
  end

  subgraph Core["chepi-core — pure domain, no IO"]
    DOM["domain: Bot, Caterva, Brain, Work, Routine, Question, Decision, Trigger…"]
    GR["guards: Limits, BusMeasurements, check"]
    RT["routine: is_due"]
  end

  UI -->|"HTTP + SSE"| Auth --> Routes
  Routes --> Hub
  Routes --> ChatRun --> Engine
  Routes --> Bus --> ChatRun
  Sched --> ChatRun
  State --> ChatRun
  State --> Engine
  State --> Storage
  State --> LocalC
  State --> Provider
  ChatRun --> Engine
  Engine --> Perm
  Engine --> Tools
  Engine --> Audit
  Engine --> Stream
  Engine --> Session
  Tools --> PT
  Provider --> PT
  Store --> Core
  Engine --> Core
  ChatRun --> Store
  Sched --> Store
  Sweep --> Store
  Stream --> EV
  PT --> Core
  GR --> Core
```

## 2. A chat turn (v1 → v1.5 → v2)

```mermaid
sequenceDiagram
  participant B as Browser
  participant D as daemon
  participant R as StrandsRuntime
  participant G as PermissionGate
  participant M as Model (provider)
  participant C as Computer port
  participant S as Store

  B->>D: POST /api/bots/:id/chat (Bearer)
  D->>S: guards: enabled · brain · no running work
  D->>S: Work(Running) + message(user) + transcript work.started
  D-)R: spawn run()
  R->>R: build_agent (session, compaction Auto, tools, gate, audit)
  R->>M: stream(prompt + history)
  M-->>R: text deltas
  R-->>D: RuntimeEvent MessageDelta → SSE message.delta + transcript
  M-->>R: tool call (exec)
  R->>G: before_tool_call
  alt policy auto
    G-->>R: proceed
  else policy ask
    G->>S: insert_question (open)
    G-->>D: SSE question.created (loop paused)
    B->>D: POST /api/questions/:id/answer (allow_once/always/deny)
    D->>S: answer_question (always → bot tool policy auto)
    D-->>G: Decision on channel
  else policy deny
    G-->>R: deny (reason to model)
  end
  R->>C: tool executes via Computer port
  R->>S: audit hook → audit_log
  M-->>R: usage metadata
  R-->>D: RuntimeEvent Usage → transcript usage row + usage table
  M-->>R: final text
  R-->>D: RuntimeEvent WorkFinished
  D->>S: finish_run: runs + usage + message(assistant) + transcript work.finished
  D-->>B: SSE message.done · work.finished(origin, usage) · usage.updated · bot.status
  D-->>B: POST response { bot_id, work_id, message }
```

## 3. Other triggers

```mermaid
sequenceDiagram
  participant Sch as scheduler (15s tick)
  participant D as daemon
  participant R as runtime
  participant B as target bot
  participant Bus as bus::deliver
  participant S as Store

  Note over Sch: Routine due (core::is_due on injected clock)
  Sch->>D: start_work_run(origin=Routine)
  D->>R: run with own session (work id)
  R-->>B: timeline work.started/finished with origin "routine"
  D->>S: routines.last_run = now

  Note over Bus: Bot A calls tool send_to_bot(to, text)
  A-->>Bus: BusSink request
  Bus->>S: peer check (same caterva) · busy check
  Bus->>S: measurements: thread depth, thread turns, pair/hour, bot/hour
  Bus->>Bus: core::guards::check(&m, &Limits::default())
  alt allowed
    Bus->>S: insert bus_messages (from,to,text,thread,depth,at)
    Bus->>D: start_work_run(origin=Bot{from,thread,depth}) detached
    D-->>B: work.started/finished { origin: "bot", from_bot }
  else denied
    Bus-->>A: error naming the limit (model sees it)
  end
```

## 4. Persistence (SQLite WAL, migrations 0001…0005)

```mermaid
erDiagram
  bots ||--o{ chats : has
  bots ||--o{ messages : writes
  bots ||--o{ works : runs
  bots ||--o{ routines : schedules
  bots ||--o{ questions : asks
  bots ||--o{ usage : spends
  bots ||--o{ audit_log : logs
  bots ||--o{ bus_messages : sends
  catervas }o--o{ bots : groups
  works ||--o{ runs : produced
  chats ||--o{ messages : thread
  works ||--o{ questions : pauses

  bots {
    text id PK
    text name
    text instructions
    int enabled
    text brain_connection
    text brain_model
    text tools
    text computer
  }
  works {
    text id PK
    text bot
    text status
    text transcript
    int transcript_lines
  }
  runs {
    int id PK
    text bot
    text work
    text origin
    text model
    int usage_input
    int usage_output
    int usage_cost_micros
  }
  questions {
    text id PK
    text bot
    text work
    text tool
    text prompt
    text input
    text decision
  }
  bus_messages {
    int id PK
    text from_bot
    text to_bot
    text text
    text thread
    int depth
    int at
  }
  session_kv {
    text key PK
    blob value
    int updated_at
  }
```

## 5. API + SSE surface

```mermaid
flowchart LR
  subgraph REST["REST /api"]
    st["GET /api/state"]
    bots["POST /api/bots · PATCH /api/bots/:id"]
    chat["POST /api/bots/:id/chat"]
    ans["POST /api/questions/:id/answer"]
    conn["GET/POST /api/connections · POST /api/connections/:id/test"]
    works["GET /api/works · GET /api/works/:id"]
    runs["GET /api/runs"]
    usage["GET /api/usage?period=today"]
    audit["GET /api/audit"]
    routines["GET/POST /api/routines · PATCH /api/routines/:id"]
  end
  subgraph SSE["SSE /api/events"]
    ev["message.delta · message.done · tool.started · tool.finished · question.created · question.answered · work.started · work.finished · usage.updated · bot.status"]
  end
  Browser --> REST
  Browser --> SSE
```

## 6. Work and run lifecycle

Every run — a chat turn, a routine firing, a bot-to-bot bus message — gets
its own `Work` (`works` row, `Running` at start). A bot has at most one
running `Work` at a time: the chat route refuses with `409` while one is
running.

```mermaid
stateDiagram-v2
  [*] --> Running: start_work_run(origin)
  note right of Running
    origin: chat | routine | bot(from, thread, depth) · webhook planned (v3)
    guards: bot enabled · brain configured · no running Work for that bot
    transcript: work.started · SSE: work.started (origin, from_bot?)
  end note

  Running --> Done: finish_run (run completes)
  Running --> Failed: fail_run (model or tool error)

  Done --> [*]: work.finished · finish_run writes runs, usage, messages, transcript
  Failed --> [*]: work.finished (error) · fail_run writes runs, usage, transcript

  state "Running (stale from previous daemon)" as Orphan
  [*] --> Orphan: daemon boots and finds works still Running
  Orphan --> Failed: sweep_stale_running_works · audit_log (Error)
```

Origins map onto the persisted rows:

| Origin | `runs.origin` | Timeline `MessageOrigin` | Session |
| --- | --- | --- | --- |
| `chat` | `chat` | chat thread | `chat-<bot>` |
| `routine` | `routine` | `Work` | the work id |
| `bot` | `bot` | `Work` | the work id |
| `webhook` (planned) | `webhook` | `Work` | the work id |

## 7. Permissions, trust and questions

Every tool call passes the `PermissionGate` (`before_tool_call`). The
policy is per bot and per tool (`bot.tools` binding: `auto`, `ask`, `deny`;
a tool without a binding is `deny`). An `ask` pauses the loop until the
human answers; the question is a row in `questions` and a card in the SPA.

```mermaid
stateDiagram-v2
  [*] --> PolicyCheck: tool call (before_tool_call)
  PolicyCheck --> Auto: policy auto
  PolicyCheck --> Denied: policy deny
  PolicyCheck --> QuestionOpen: policy ask

  Auto --> Executing: proceed
  Executing --> [*]: audit_log (Ok | Error)

  Denied --> [*]: deny(reason) → model sees why

  QuestionOpen --> AllowOnce: answer allow_once
  QuestionOpen --> AllowAlways: answer always
  QuestionOpen --> Denied: answer deny

  AllowOnce --> Executing: Decision over channel (loop resumes)
  AllowAlways --> Executing: persist bot tool policy = auto · Decision over channel
  Denied --> [*]: deny(reason) → model sees why

  note right of QuestionOpen
    id q-<secs>-<n> (restart-safe) · input stored (questions.input)
    SSE: question.created · GET /api/state returns open questions
    after a daemon restart the SPA restores their cards (deduped)
  end note

  note right of AllowAlways
    persist_tool_trust → put_bot; a failed persist is logged, not fatal
  end note
```

## 8. Sessions and the caterva bus

A conversation is a strands session keyed by a string id. Chat turns share
one session per bot (`chat-<bot>`); every work (routine, bot message,
webhook) gets a session named after its own work id, so unattended runs never
pollute the chat's context. Sessions are persisted through `StoreStorage`
in `session_kv` (schema v3) and compacted automatically.

```mermaid
flowchart LR
  Chat["chat turn"] --> CS["session chat-<bot>"]
  Routine["routine firing"] --> WS["session = work id"]
  BotMsg["bus message"] --> WS
  Hook["webhook (v3)"] --> WS

  CS --> SM["SessionManager (strands)"]
  WS --> SM
  SM --> KV[("session_kv")]
  SM --> Comp["compaction · ContextManagerStrategy::Auto"]

  BotMsg --> Bus["bus::deliver (send_to_bot)"]
  Bus --> Guards{"guards: depth < 3 · turns < 40 · pair < 10 · bot/hour < 30"}
  Guards -->|Allow| BM[("bus_messages (from, to, thread, depth)")]
  BM --> WS
  Guards -->|Deny| Deny["error naming the limit → the model sees it"]
```

The four limits are `chepi_core::guards::Limits::default()`: max chain depth
3, max turns per thread 40, max messages per pair 10, max messages per bot
per hour 30. Each denial names the limit hit, the measurement and the limit.

## 9. v3: computers, ingress and relay (planned)

The three crates exist as empty workspace members; the ports they implement
(`Computer`, `Ingress`, runtime delegation) already exist in `chepi-port`.

```mermaid
flowchart LR
  Sources["Webhook sources"] -->|POST /hooks/:source + token"| Ingress
  Ingress["chepi-ingress · planned"] -->|accepts event → start_work_run(Webhook)"| Daemon["chepi-daemon"]
  Daemon -->|runs with origin webhook| Runtime["chepi-runtime"]
  Daemon -->|picks the bot's computer| Computer["chepi-computer · planned"]
  Computer -->|container: exec in container| Docker["Docker / Podman"]
  Computer -->|devbox SSH: exec remotely| Devbox["devbox (SSH)"]
  Runtime -->|delegation tool| Relay["chepi-relay · planned"]
  Relay -->|drives a harness session| CLI["gentle relay · opencode"]
  Computer -.->|implements Computer| Port["chepi-port"]
  Ingress -.->|implements Ingress| Port
  Relay -.->|implements runtime delegation| Port
```

## 10. Crate dependencies (Cargo)

The compile-time DAG, as declared in each crate's `Cargo.toml`. It is
stricter than the conceptual flow: `chepi-core` has no dependencies,
`chepi-port` depends only on it, and `chepi-daemon` is the only binary.

```mermaid
flowchart BT
  core["chepi-core"]
  port["chepi-port"] --> core
  store["chepi-store"] --> core
  runtime["chepi-runtime"] --> core
  runtime --> port
  provider["chepi-provider"] --> core
  provider --> port
  provider --> runtime
  daemon["chepi-daemon"] --> core
  daemon --> port
  daemon --> store
  daemon --> runtime
  daemon --> provider
  computer["chepi-computer · v3 placeholder"] -.-> port
  ingress["chepi-ingress · v3 placeholder"] -.-> port
  relay["chepi-relay · v3 placeholder"] -.-> runtime
```

`chepi-computer`, `chepi-ingress` and `chepi-relay` are empty members today
(no dependencies); the dashed edges show the direction design.md §4
prescribes for v3.
