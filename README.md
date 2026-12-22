# chepi

> **chepi** — lunfardo, de «che, pibe»: el que hace los mandados.
> A personal, multi-purpose agent orchestrator. Every bot has its own brain
> (provider + model), its own computer, its routines, and its peers.
> Groups of bots are **catervas**.

Status: **v2 shipped** — chat with streaming, per-bot routines, permission
cards with trust, session memory, and the caterva bus (bot-to-bot messages)
are running against real providers. 155 offline tests.

## What it is

- **Strands-powered runtime**: chepi's agent loop, tools, permissions and
  context are bindings over the [strands-agents](https://github.com/strands-agents) SDK
  (pinned 0.1): you pick the model, chepi owns the rest.
- **Per-bot brains**: bring your own providers — OpenRouter, Anthropic, or
  any OpenAI-compatible endpoint (OpenAI, NanoGPT, Nan, local, …).
- **Multipurpose**: not a code agent — a personal agent that automates
  general work (projects over an Obsidian vault, research, triage, code when
  useful).
- **Permissions first**: every tool call passes a per-bot, per-tool policy
  (`auto` / `ask` / `deny`); `ask` pauses the loop until you answer, and
  "always allow" persists the trust.
- **Caterva bus**: bots in the same caterva message each other through
  anti-loop guards (chain depth, thread turns, pair rate, hourly cap).
- **Measured, not metered**: usage (tokens) is displayed per bot and per
  run; no hard caps.

## Stack

- **Rust workspace** (`crates/chepi-*`), edition 2024.
- **strands-agents** for the agent loop; **rusqlite** (bundled SQLite, WAL)
  for persistence.
- **axum** daemon: REST + SSE API, routine scheduler, static UI serving.
  One binary, systemd on a Linux box.
- **Svelte 5 + Vite** SPA served by the daemon.

## Layout

```
crates/
  chepi-core/      pure domain (bots, catervas, works, routines, bus guards)
  chepi-port/      traits + fakes (Provider, Computer, Ingress, KeySource…)
  chepi-runtime/   the agent runtime: bindings over strands
  chepi-provider/  model providers (openai-compat, openrouter, anthropic)
  chepi-computer/  exec targets (placeholder: container/devbox later)
  chepi-relay/     delegation to external runtimes (placeholder)
  chepi-store/    SQLite migrations + repositories
  chepi-ingress/   webhooks (placeholder)
  chepi-daemon/    the binary: API, SSE, scheduler, config
    └── ui/        Svelte 5 + Vite SPA (built to ui/dist, served at /)
docs/
  architecture.md  architecture diagrams (crates, flows, ER, lifecycle)
  infra.md         deployment on a devbox: today vs target
design.md         the design document (start here)
odd/tasks/        feature specs and task ledgers
```

## Build and run

Prerequisites: Rust 1.100+ (`rustup` will pick up `rust-toolchain.toml`),
Node 20+ for the UI.

```sh
# UI (the daemon serves crates/chepi-daemon/ui/dist)
cd crates/chepi-daemon/ui && npm install && npm run build && cd ../../..

# Daemon (build and run)
cargo build --release -p chepi-daemon
CHEPI_TOKEN=<your-token> ./target/release/chepi-daemon
```

The daemon listens on `127.0.0.1:8787` by default and requires
`CHEPI_TOKEN`; every API request carries it as a bearer token. Other
environment variables (`CHEPI_ADDR`, `CHEPI_STATE_DIR`, `CHEPI_DB`,
`CHEPI_UI_DIST`) are optional and documented in
`crates/chepi-daemon/src/config.rs`.

Model credentials never live in the database: they are read from the OS
keyring when one exists, or from `~/.local/state/chepi/keys/` (files with
`0600` permissions) otherwise. On Linux without a secret service the file
backend is the default.

## Tests

```sh
cargo test --workspace        # 155 offline tests, no keys or network needed
cd crates/chepi-daemon/ui && npm run check
```

Live provider tests are `#[ignore]`d: they run only when a key is present
(see `crates/chepi-provider/tests/live_openrouter.rs` and
`live_openai_compatible.rs` for the environment knobs).

## Documentation

- [`design.md`](design.md) — the design document: vocabulary, architecture,
  build order. Start here.
- [`docs/architecture.md`](docs/architecture.md) — diagrams of the running
  system: layers, chat turn, triggers, persistence, lifecycle, permissions.
- [`docs/infra.md`](docs/infra.md) — how chepi deploys on a devbox today
  and what the target deployment looks like.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at
your option.
