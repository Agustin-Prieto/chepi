# CI + operational robustness

## Specs

- S1: CI (GitHub Actions, `.github/workflows/ci.yml`): on push/PR to `main`,
  jobs: (a) Rust — `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -D warnings`, `cargo test --workspace`, with cargo cache;
  (b) UI — `npm ci && npm run check && npm run build` in
  `crates/chepi-daemon/ui` with npm cache. CI must be green on `main`
  before the PR merges, so fmt/clippy findings are fixed first in this
  same branch (S2).
- S2: Formatting and lints clean: `cargo fmt --all` applied (254 diff
  hunks found), all clippy warnings fixed (41, mostly in tests) and the
  unused `readme`/`keywords`/`categories` fields removed from
  `[workspace.package]` (no crate inherits them). No behavior change:
  `cargo test --workspace` stays 155 passed.
- S3: Logging: replace every `eprintln!` (21 sites in chepi-daemon) with
  the `tracing` crate: `tracing-subscriber` with `EnvFilter`
  (`RUST_LOG`, default `info`), spans/levels appropriate to each site
  (sweep results, scheduler fires and errors, chat run failures, main
  startup with config summary — token never logged). Library crates
  without logs stay as they are.
- S4: Graceful shutdown: `main.rs` uses
  `axum::serve(...).with_graceful_shutdown`; SIGTERM/SIGINT trigger a
  shutdown that stops accepting new requests, closes SSE connections,
  aborts the scheduler tick loop, and gives in-flight runs a bounded grace
  window (constant, documented) before exiting; works still `Running` at
  exit are left to the startup sweep (existing behavior, now bounded).
- S5: `GET /api/health` (no auth): JSON `{ "status": "ok", "version": …,
  "db": "ok" }` — checks the store is reachable; intended for systemd
  watchdog/monitoring. Version from `env!("CARGO_PKG_VERSION")`.
- S6: `LocalComputer::exec` gains a timeout (constant 60 s unless a test
  overrides it) so a hung command cannot block the runtime forever; a
  timed-out exec returns an error naming the timeout. Test: a command
  that sleeps past the timeout returns the timeout error, not a hang.
- S7: SQLite `busy_timeout` (5 s) set on every connection in
  `chepi-store` (pragma alongside WAL/NORMAL/foreign_keys). Test: a
  second connection holding a write lock no longer errors immediately
  (`database is locked`); the busy handler waits.

## Tasks

- T1 (S2): fmt + clippy clean — inline — commit `style: …`
- T2 (S1): CI workflow — inline — commit `ci: …`
- T3 (S3, S4, S5): tracing + graceful shutdown + /api/health — inline —
  commit(s); test-first where behavior is observable (health endpoint
  test, shutdown smoke in integration test if practical)
- T4 (S6, S7): exec timeout + busy_timeout — inline — test-first — commit
- T5: PR base `main`, user merges; CI green on the PR before handing it
  over

## Log

- L1 (2026-12-21, user, verbatim): «mergeado» (package 1 merged; package 2
  starts per the approved order 1→2→3→4)
- L2 (2026-12-21, audit context): findings — no CI, eprintln-only logging,
  no graceful shutdown (main.rs:83), no health endpoint, exec without
  timeout (computer.rs:49-66), no busy_timeout (store.rs:56-60).
