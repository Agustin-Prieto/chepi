# Changelog

All notable changes to chepi are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); the project does
not cut versioned releases yet — `main` carries the unreleased work and each
entry lists when it shipped.

## [Unreleased]

### v2 — caterva bus (2026-12-18)

- `send_to_bot` tool: a bot can message a peer in the same caterva.
- Anti-loop guards on every bus delivery: chain depth (3), turns per thread
  (40), messages per pair (10), messages per bot per hour (30); denials name
  the limit hit and the model sees the reason.
- `bus_messages` table (migration 0005); bus threads keep `thread` and
  `depth`; the receiving bot runs detached with origin `bot` and its replies
  can continue the thread.
- Timeline shows bot-originated works with a `Bot · <sender>` badge.

### v1.5 — permission cards and session memory (2026-12-18)

- Permission cards restored after a daemon restart: open questions survive
  (migration 0003 `session_kv`, 0004 `questions.input`), ids are
  restart-safe (`q-<secs>-<n>`).
- "Always allow" persists the per-tool policy on the bot (`auto`).
- Session memory between turns: strands sessions are stored per chat and
  per work through `StoreStorage`, with automatic context compaction.

### v1 — orchestrator (2026-12-17)

- Workspace skeleton: nine crates, pure `chepi-core`, ports and fakes in
  `chepi-port`.
- Runtime: `chepi-runtime` bindings over strands-agents 0.1 (model, tools,
  permission gate, audit hook, stream mapping).
- Providers: OpenRouter, OpenAI-compatible and Anthropic connections;
  credentials only via `KeySource` (OS keyring or `0600` files).
- Daemon: axum REST API + SSE event hub (message deltas, tool and question
  events, work lifecycle, usage updates), SQLite persistence (migrations
  0001–0002), transcript JSONL per work.
- Routine scheduler (15 s tick) and per-bot toggles.
- Usage ledger per run and per bot; Activity and Transcript screens.
- Svelte 5 SPA: chat with streaming, bot settings, model picker, create bot,
  caterva rail; dark headerless shell.
