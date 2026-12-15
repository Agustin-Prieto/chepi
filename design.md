# Chepi — Design Document

> **chepi** — lunfardo, de «che, pibe»: el que hace los mandados.
> **caterva** — un grupo de bots.

Status: draft v1 · December 2026 · Owner: Agustín Prieto

---

## 1. What Chepi is

Chepi is a personal, multi-purpose agent orchestrator. Each **bot** is a
personal agent that can converse, run routines, use tools, and talk to other
bots. Bots are *not* code-development agents specifically: the goal is to
automate general personal work — project management over a vault of notes,
email triage, research, finance summaries, code when needed.

It replaces a Grok-based workflow (grokbot) whose limits were: bots locked to
one provider, scheduling limited to what the platform offered, no local
tool execution (worked around via SSH to a DevBox), and no real control over
spend.

Core ideas:

1. **Chepi's own runtime by default.** We own the agent loop, tools,
   permissions and context. Other agent runtimes (pi/gentle-shell, opencode,
   claude, codex) and remote machines (devboxes over SSH) are *optional
   connections*, enabled per bot.
2. **Every bot has its own brain.** A brain is a provider connection + a
   model + parameters. Providers are user-owned accounts (OpenRouter, Nan,
   Anthropic, Google, any OpenAI-compatible endpoint).
3. **Every bot can have its own computer.** A computer is where tools
   execute: a local directory, a container, or a remote devbox. A bot without
   a computer only converses.
4. **Groups are catervas.** Bots in a caterva share a workspace, a library,
   and the default peer graph (they may talk to each other).

Non-goals (explicit): multi-tenant SaaS, billing/credits, sharing bots
between users, cloud microVM sandboxes.

---

## 2. Vocabulary

| Term | Meaning |
| --- | --- |
| **Bot** | A personal agent: persona + brain + runtime + computer + tools + routines + peers |
| **Bot status** | `enabled`/off plus `running` (a work in progress now) — drives the rail dot and pulse |
| **Caterva** | A group of bots: shared workspace, library, default peer graph |
| **Brain** | provider connection + model + params for one bot |
| **Runtime** | Who runs the agent loop. Default: chepi's own harness. Others are connections |
| **Computer** | Where tools execute (local dir / container / devbox SSH) |
| **Connection** | Anything a bot may use: provider, runtime, computer, service (Gmail, GitHub, …) |
| **ChatSession** | The bot's persistent conversation with the human («its mind») |
| **Work** | A job with its own session (fired by a routine, a bot message, a webhook) |
| **Timeline** | The chat view: human messages + bot replies + work results (projection, not context) |
| **Routine** | A scheduled job on a bot, with an on/off toggle |
| **Workflow** | A multi-step automation with guards and human gates, possibly cross-bot |
| **Library** | A bot's persistent notes and documents |
| **Usage** | Tokens and cost per run, measured and displayed (no hard caps) |

---

## 3. The three orthogonal axes

These are kept strictly separate; mixing them is the classic design error.

```
Bot
 ├── persona        name, color, instructions (≤ 8192 bytes)
 ├── brain          provider connection + model + params
 ├── runtime        chepi (default) | delegated (gentle, opencode, claude, …)
 ├── computer       local dir | container | devbox SSH | none
 ├── tools          registry: enabled tools + permission policy per tool
 ├── routines       scheduled jobs
 ├── peers          allowed bot-to-bot edges (defaults from caterva)
 └── library        persistent notes/documents
```

- **Brain (who thinks):** the provider catalog a bot can choose from is the
  catalog of *its* connections. Credentials live in the OS keychain (fallback:
  `0600` file); they are never returned by the API and never logged.
- **Runtime (who runs the loop):** chepi's own harness by default. Delegation
  to an external runtime is a per-bot, opt-in connection.
- **Computer (where tools run):** tools never execute directly; they always go
  through a `Computer` port. The computer is the real security boundary.
- **Status (enabled / running):** a bot carries an `enabled` flag checked by
  the core guards; `running` is derived (at least one work in progress),
  never stored. Routines have their own on/off toggles, independent of it.

A bot without a computer still works: it converses, reads its library, fetches
the web (through chepi's own fetch, not the computer).

---

## 4. Architecture

Hexagonal, single daemon, event-driven core.

```
              UI web (static Svelte, SSE) · CLI · (later) Tauri
                                │ HTTP + SSE (own token)
┌───────────────────────────────▼────────────────────────────────┐
│                        daemon chepi (one binary)               │
│                                                                │
│  API (axum: REST + SSE)                                        │
│        │                                                       │
│  ┌─────▼────────────────── CORE (pure domain) ──────────────┐  │
│  │ Bot · Caterva · Chat/Work · Routine · Workflow            │  │
│  │ Bus (peers, limits, anti-loop) · Usage · Audit            │  │
│  └──┬──────────┬──────────────┬──────────────┬──────────────┘  │
│     │port      │port          │port          │port             │
│  ┌──▼───────┐ ┌▼────────────┐ ┌▼───────────┐ ┌▼─────────────┐ │
│  │ Runtime  │ │ Provider     │ │ Computer   │ │ Ingress      │ │
│  │ (chepi + │ │ (LLM clients)│ │ (exec      │ │ (webhooks,   │ │
│  │ delegate)│ │              │ │  targets)  │ │  services)   │ │
│  └──┬───────┘ └──┬───────────┘ └──┬─────────┘ └──────────────┘ │
└─────┼────────────┼────────────────┼─────────────────────────────┘
      │            │                │
  gentle relay,  OpenRouter,      local dir · container ·
  opencode,      Anthropic,       devbox SSH
  claude         Google, Nan
```

Rules:

- The **core knows nothing** about HTTP, LLMs or SSH.
- Every external dependency enters through a **port** (trait) implemented in
  an adapter crate. Fakes live beside the ports for tests.
- **One process.** The daemon is a single binary run by systemd on the
  DevBox. UI is a static SPA served by the daemon; reach it from any browser
  (Windows/Linux laptop, phone) over the tailnet.
- **All state in SQLite** (WAL) — the daemon can restart and rebuild.
  Location from config (default `~/.local/state/chepi/chepi.db`).

### Crates

```
chepi/
├── crates/
│   ├── chepi-core/       pure domain: types, routine logic, bus guards,
│   │                     limits, workflows. No tokio, no IO.
│   ├── chepi-port/       traits: Provider, AgentRuntime, Computer, Ingress,
│   │                     ToolSource. Plus fakes for tests.
│   ├── chepi-runtime/    bindings over strands: engine, permissions,
│   │                     providers, tools, session, stream mapping.
│   ├── chepi-provider/   provider clients: openai-compat (OpenRouter, Nan),
│   │                     anthropic, google. Implement Provider.
│   ├── chepi-computer/   local (v1), container (v3), ssh/devbox (v3).
│   ├── chepi-relay/      delegation to external runtimes (gentle relay,
│   │                     opencode). v3.
│   ├── chepi-store/      SQLite: migrations + repositories.
│   ├── chepi-ingress/    webhooks with per-source tokens. Port exists from
│   │                     v1; HTTP implementation lands with v3.
│   └── chepi-daemon/     binary: axum, SSE, config, tracing, scheduler, ui
│                         static serving.
└── ui/                   Svelte + Vite SPA -> static assets served by daemon.
```

Dependency direction, always inward:
`daemon → runtime/relay/provider/computer/ingress → core ← port`.

---

## 5. Event-driven core

One pipeline, many sources. Every trigger becomes the same thing:

```rust
enum Trigger {
    Chat { bot, text },               // human message
    RoutineFired { bot, routine },    // scheduler
    BotMessage { from, to, text },    // bot-to-bot bus (v2)
    Webhook { source, payload },      // external hooks (v3)
    ServiceEvent { service, .. },     // Gmail/Telegram/… events (v3)
}
```

Pipeline:

```
Trigger ──► guards (bot exists & enabled · caterva · bus limits · spend view)
        ──► decide: ChatSession (conversation) or Work (own session)
        ──► runtime.execute(...) ──► progress events ──► timeline + SSE
        ──► result ──► ledger + timeline (origin badge + transcript link)
```

Guards are where the anti-loop lives: max depth of bot→bot chains, max turns
per thread, rate limit per pair, max messages per bot per hour. Usage is
measured and displayed (Activity) but never auto-enforced (owner's decision).

The chat timeline is a **projection**: what the bot "thinks" is only its
ChatSession history; work results appear in the timeline as messages with an
origin badge and a link to the work transcript, but do not pollute the
conversation context.

---

## 6. The chepi runtime (bindings over Strands)

Decision (post-spike): the own-harness plan was replaced by **bindings over
[`strands`]** (Strands Agents Rust SDK, Apache-2.0, developer preview 0.1).
Strands runs in-process and owns the agent loop, tools, hooks, interventions,
sessions and streaming; chepi-runtime maps our domain onto it instead of
reimplementing it. Spike proof on branch `spike/strands-runtime`: HITL maps
to Question/Decision with a paused loop, a hand-written `Model` covers any
provider Strands does not ship, and OpenRouter goes through the `openai`
feature's `base_url` seam.

```
chepi-runtime/
├── engine.rs      Bot → strands::Agent: system prompt from persona +
│                    instructions, enabled tools, per-tool permission policy.
├── permissions.rs  chepi auto|ask|deny → strands InterventionHandler:
│                    auto → proceed, deny → deny, ask → HumanInTheLoop
│                    confirm; the ask callback enqueues the chepi Question
│                    and suspends until the Decision arrives (SSE → API).
│                    "Always allow for this bot" maps to HITL trust.
├── provider.rs    chepi provider connections → strands Model:
│                    OpenRouter/OpenAI-compatible via the openai feature
│                    (Chat Completions + base_url), Anthropic via its
│                    feature, anything else (Nan, Google) as a small custom
│                    Model impl (spike: ~30 lines).
├── tools.rs       chepi tool registry → strands tools (#[tool]); every
│                    tool executes through the Computer port, and each
│                    auto-approved execution still goes to the audit log.
├── session.rs     ChatSession/Work history → strands SessionManager over
│                    our Storage (chepi-store); conversation/context
│                    managers map to compaction.
└── stream.rs      strands AgentStreamEvent → chepi SSE events
                    (message.delta, tool.started, …).
```

Design rules, unchanged in intent:

- chepi **never talks to a concrete LLM**: a provider connection is a
  `Model` impl; the agent loop is Strands'.
- Tools **never execute directly**: they go through `Computer`. Strands'
  sandbox seam is bound per bot to its computer; the loop does not know
  whether it is a local dir, a container or a devbox.
- Every auto-approved tool execution is written to the **audit log** (what,
  on which computer, outcome). Implemented as a Strands hook.
- Dependency risk accepted: strands is 0.x and may break the API on minor
  releases; pin the exact version and budget small migrations.

### Tool families

| Family | v1 core | v2+ integrations (service connections) |
| --- | --- | --- |
| Action | `exec`, `fs` (read/write/edit/glob/grep), `http`, `web_fetch` | Gmail, Calendar, Telegram, GitHub, Drive/Sheets, RSS |
| Conversation | `ask_user`, `done`, `send_to_bot` | — |
| Knowledge | `library` (read/write own notes & documents) | search over a connected vault/folder |

Tools are enabled per bot; each carries a permission policy. A finance bot
does not see `exec`; a code bot does.

### End-to-end flows

**Human chats with a bot**

1. `POST /bots/:id/chat` → auth → `Trigger::Chat`.
2. Guards pass → load ChatSession → `runtime.execute()`.
3. Loop builds context (persona + instructions + compacted history), calls
   provider, runs tools against the computer.
4. Deltas and tool calls → events → SSE + timeline rows.
5. Permission ask → Question card → human Decision → loop resumes.
6. On finish: reply to timeline, Usage to ledger, cost visible in Activity.

**A routine fires**

1. Scheduler tick (state in SQLite) sees a due routine → `Trigger::RoutineFired`.
2. Same pipeline, but decides `Work` (own session).
3. Result appears in the bot's timeline with a «Routine · 08:00» badge and a
   link to the work transcript.

**A bot messages another bot (v2)**

1. A Work ends with `send_to_bot(other, …)` → `Trigger::BotMessage`.
2. Bus guards (same caterva? depth? rate?) → `Work` on the target bot.
3. The cycle closes only through core limits, never model goodwill.

---

## 7. Persistence

SQLite (WAL). Tables: `bots`, `catervas`, `connections`, `chats`, `messages`,
`works`, `runs`, `routines`, `questions`, `usage`, `audit_log`.

- Migrations versioned in `chepi-store`.
- Work transcripts stored as JSONL (one file per work under the state dir);
  the DB keeps pointers and index fields.
- Library = real files under each bot's home (`~/.local/state/chepi/bots/<id>/`),
  surfaced as tools and in the UI.
- `bots` carries `enabled` and `color`; `running` is derived from running
  works, never stored.
- Timeline rows record their origin (`chat` | `routine` | `work`), the work
  transcript pointer, and the usage of the run that produced them.

---

## 8. Providers and credentials

| Connection type | Examples | Used for |
| --- | --- | --- |
| **LLM provider** | OpenRouter, Nan, Anthropic, Google, OpenAI-compatible | the brain |
| **Runtime** | pi/gentle-shell, opencode, claude, codex | delegating work to another harness |
| **Computer** | local, container, devbox SSH | where tools execute |
| **Service** | Gmail, Calendar, Telegram, GitHub, vault/folder | world data & actions |

- Credentials in the OS keychain (`keyring`), fallback to `0600` file. Never
  returned by the API, never logged.
- The model picker for a bot lists the models of *its* provider connections
  (search by name/id/provider, grouped by provider, custom id last — same UX
  as gentle-shell-gpui's pickers).
- Usage: tokens and cost per call when the provider reports it (OpenRouter
  returns cost per response); CLI runtimes report `usage` in their JSONL.

Open questions to confirm at build time:
- **Nan**: exact provider (NanoGPT? Nebius? local?). If OpenAI-compatible it
  enters through the generic connection with zero new code.
- Gentle relay: exact message to inject a prompt into a live session (needed
  only for delegated gentle bots). Verified capability set exists in
  `gentle-shell-gpui`'s `crates/pi-rpc/src/remote/relay.rs`.

---

## 9. UI (web, from v1)

Design source: `design/chepi-shell/` — `01-caterva-rail.html` is the chosen
shell, extended by artboards `04`–`09`; `02`/`03` are kept as alternatives.

- Static SPA (TypeScript + Svelte + Vite) served by the daemon at `/`;
  API under `/api/*`; SSE under `/api/events`.
- Auth: single bearer token (config), suitable for personal/tailnet use.
- Dark-first theme.
- **Three headerless zones** — none of the three carries a top bar:
  - **Left rail (264 px):** starts with a search box (bots, catervas, works)
    and `⌘K`, then bots grouped by caterva with a `+` per caterva to create a
    bot; each row shows a status dot (green = enabled, grey = off) and either
    last activity or a violet pulse while a work runs; the active bot row has
    a violet left bar. Footer: today's measured usage (`$0.42 today · 41
    runs`) and links to Connections and Activity.
  - **Main column:** the bot identity (`Engineer · provider · model ·
    computer`) is the first line inside the scrolling timeline, not a bar;
    then messages, expandable tool-call cards, permission question cards (loop
    paused; Allow once / Always allow for this bot / Deny), and routine and
    work results with an origin badge (`Routine · 08:00`), transcript link and
    per-run usage. The composer carries the brain chip and send.
  - **Right sidebar (300 px):** starts with a tab strip — `Status` (brain,
    computer, running now), `Routines` (toggles), `Usage` (this bot, all
    bots) — and contextual tabs on other screens (`Sections`/`Audit`,
    `Run`/`Usage`, `By bot`/`Periods`, `Auth`/`Keychain`).
- **Screens (v1):** chat + timeline · bot settings (persona, brain, tools
  with `auto|ask|deny`, routines) · model picker dialog (only the bot's own
  provider connections, grouped, searchable, custom id last) · create bot
  (from a caterva's `+`, with computer choices) · connections by type ·
  activity (today's usage, recent runs, audit log) · work transcript
  (read-only projection of one JSONL run, per-call usage).
- **Narrow screens (≤ 1120 px):** the right sidebar hides; the left rail
  becomes a drawer (`min(292px, 84vw)`) opened from a floating button in the
  top-right corner, closed by backdrop, `Escape` or choosing a bot, and inert
  while closed.
- **SSE events (`/api/events`):** `message.delta`, `message.done`,
  `tool.started`, `tool.finished`, `question.created`, `question.answered`,
  `work.started`, `work.finished`, `usage.updated`, `bot.status`. After a
  reconnect the client re-reads `GET /api/state`.
- **API surface the shell needs:** `GET /api/state` (bots with status,
  catervas, running works, usage today), `POST /api/bots`, `PATCH /api/bots/:id`,
  `POST /api/bots/:id/chat`, `POST /api/questions/:id/answer`,
  `PATCH /api/routines/:id`, `GET/POST /api/connections`,
  `POST /api/connections/:id/test`, `GET /api/works?status=running`,
  `GET /api/works/:id`, `GET /api/usage?period=today`, `GET /api/audit`.
- **Use cases (v1):** chat with a bot and watch the stream · answer a
  permission ask to resume a paused loop · toggle a routine · change a bot's
  model from the picker · add or test a connection · create a bot in a caterva ·
  open a work transcript from the timeline · check activity and the audit log ·
  switch bots from the rail search or `⌘K`.
- Later (Tauri) wraps the same SPA if a desktop app is ever needed.

---

## 10. Build order

| Step | Delivers | Runs on the DevBox at the end |
| --- | --- | --- |
| 1 | Workspace skeleton, core + ports + fakes, core tests | `cargo test` |
| 2 | chepi-runtime bindings over strands: Bot → Agent, permissions → HITL Question/Decision, tools over Computer::Local, session seam | deterministic tests with strands::testing::MockModel, no LLM |
| 3 | Provider connections (OpenRouter via openai feature, custom Model for the rest) + SSE streaming | first real conversation |
| 4 | API + shell UI (`design/chepi-shell` 01): chat, create bot, timeline, model picker | chat in the browser |
| 5 | Bot settings + routine scheduler + toggles | first unattended job |
| 6 | Usage ledger + Activity + work transcript | v1 complete |

After v1: permission cards + compaction (v1.5) · caterva + bot-to-bot bus +
service tools (v2) · container/devbox computers + runtime delegation +
webhooks (v3) · voice, polished Library (v4).

### Test strategy

| Level | Tests | With |
| --- | --- | --- |
| Core unit | bus guards, limits, routines, workflows | pure, no IO |
| Runtime integration | bindings: permissions → Question/Decision, tool execution via Computer, session seam, stream mapping | strands::testing::MockModel + FakeComputer |
| Provider contracts | each client against recorded fixtures | recorded JSON, no network |
| End-to-end | API → core → runtime → SSE | daemon with all fakes |

---

## 11. Background: what replaced what (from grokbot)

| grokbot | chepi |
| --- | --- |
| Bots locked to grok's models | per-bot brain from user-owned providers |
| Routines on the platform | chepi scheduler: any cadence, per-bot toggle |
| Bot-to-bot chat | caterva bus with core-enforced guards |
| «Bot's computer» (cloud VM) | per-bot computer: local dir → container → devbox |
| SSH hack to save tokens | daemon on the DevBox = the computer is already there; SSH is just another computer connection |
| Weekly usage limit | measure and display only; anti-loop is structural |
| Manual operativo as truth | same: the vault stays the source of truth; instructions are a pointer + hard rules (Gentle's 8192-byte instruction limit) |

The ai-vaults workflow (PM/Engineer/Reviewer over task notes) is *one
configured instance* of chepi's model, not a special case in the code.
