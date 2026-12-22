# OSS foundations

## Specs

- S1: License the repository dual **MIT OR Apache-2.0** (user decision,
  2026-12-21): add `LICENSE-MIT` and `LICENSE-APACHE` at the repo root,
  `license = "MIT OR Apache-2.0"` in `[workspace.package]`, inherited by all
  crates. No per-file headers (keep it light; NOTICE file not required).
- S2: README must describe the real state of the project (auditorium
  finding): status line reflecting v2 shipped (chat, routines, permissions,
  memory, caterva bus; 155 tests), the real crate layout (`ui` lives in
  `crates/chepi-daemon/ui`, runtime is "bindings over strands"), only the
  implemented providers (OpenRouter, OpenAI-compatible, Anthropic — no
  "google"), and complete build/run/test instructions for a new contributor
  (prerequisites, SPA build, `CHEPI_TOKEN`, run daemon, run tests). Links to
  `design.md`, `docs/architecture.md`, `docs/infra.md`.
- S3: CONTRIBUTING.md: prerequisites (Rust 1.100+/edition 2024, Node 20+),
  how to build and run the suite (`cargo test --workspace`, `npm run check &&
  npm run build`), live tests are `#[ignore]`d and opt-in via env keys, branch
  + PR conventions (base `main`, one PR per work unit, user merges), where
  tests live (inline `#[cfg(test)]` vs `tests/`), code style (English
  comments/identifiers, sentence-style test names).
- S4: CHANGELOG.md: Keep a Changelog format, `## [Unreleased]` section with
  v1 (steps 1–6), v1.5 (permission cards + compaction), v2 (caterva bus)
  entries.
- S5: `rust-toolchain.toml` pinning `1.100.1` (installed toolchain).
- S6: Every `crates/*/Cargo.toml` gets `description` and inherits
  `license`/`repository`/`version`/`edition` from `[workspace.package]`
  (add `repository`, `readme`, `keywords`, `categories` to
  `[workspace.package]`).
- S7: The already-written `docs/architecture.md` and `docs/infra.md` ship in
  this same PR (user approved 2026-12-21: "Los docs los commiteo junto con el
  paquete 1").

## Tasks

- T1 (S1, S5, S6): Licenses + toolchain + Cargo metadata — inline — commit
- T2 (S2): README rewrite — inline — commit
- T3 (S3, S4): CONTRIBUTING + CHANGELOG — inline — commit
- T4 (S7): docs/architecture.md + docs/infra.md — inline — commit; open PR
  base `main`; user merges

## Log

- L1 (2026-12-21, user, verbatim): «ok vamos con ese orden recomendado 1 ->
  2 -> 3 -> 4. primero charlemos de que trata cada una. vamos con la 1,
  explicame las licencias mit y apache»
- L2 (2026-12-21, user, verbatim): «dale» (approving dual MIT OR Apache-2.0
  and starting package 1)
- L3 (2026-12-21, audit context): 21-finding OSS/DX audit mapped in table
  `chepi-audit-findings`; package 1 = repo basics (license, README,
  CONTRIBUTING, CHANGELOG, toolchain, crate metadata).
