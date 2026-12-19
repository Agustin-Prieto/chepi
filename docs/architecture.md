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
