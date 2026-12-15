# chepi

> **chepi** — lunfardo, de «che, pibe»: el que hace los mandados.
> A personal, multi-purpose agent orchestrator. Every bot has its own brain
> (provider + model), its own computer, its routines, and its peers.
> Groups of bots are **catervas**.

Status: design phase. See [`design.md`](design.md).

## What it is

- **Own runtime by default**: chepi runs its own agent loop, tools,
  permissions and context. External runtimes (pi/gentle-shell, opencode,
  claude, codex) and remote machines (devboxes) are optional per-bot
  connections.
- **Per-bot brains**: bring your own providers (OpenRouter, Anthropic, Google,
  any OpenAI-compatible endpoint).
- **Multipurpose**: not a code agent — a personal agent that automates
  general work (projects over an Obsidian vault, research, triage, code when
  useful).
- **Measured, not metered**: usage (tokens/cost) is displayed per bot and per
  run; no hard caps.

## Stack

Rust workspace (`crates/chepi-*`), SQLite, axum + SSE daemon, static
Svelte UI served by the daemon. One binary, systemd on a Linux box.

## Layout

```
crates/
  chepi-core/      pure domain (bots, catervas, routines, bus, workflows)
  chepi-port/      traits + fakes (Provider, AgentRuntime, Computer, Ingress)
  chepi-runtime/   the own harness: loop, tools, permissions, context
  chepi-provider/  LLM clients (openai-compat, anthropic, google)
  chepi-computer/  exec targets (local; container/devbox later)
  chepi-relay/     delegation to external runtimes (later)
  chepi-store/     SQLite migrations + repositories
  chepi-ingress/   webhooks (later)
  chepi-daemon/    the binary: API, SSE, scheduler, config, static UI
ui/                Svelte SPA
design.md          the design document (start here)
```
