# Contributing to chepi

Thanks for helping. chepi is a personal agent orchestrator: every bot has
its own brain (provider + model), its own computer, its routines and its
peers. Before touching code, skim [`design.md`](design.md) (vocabulary and
architecture) and [`docs/architecture.md`](docs/architecture.md) (the
running system).

## Prerequisites

- **Rust 1.100+** — `rustup` installs the pinned toolchain from
  `rust-toolchain.toml` automatically.
- **Node 20+** for the SPA (npm).
- No keys or network access are needed to build or run the test suite.

## Build

```sh
cargo build --workspace
cd crates/chepi-daemon/ui && npm install && npm run build
```

## Test

```sh
cargo test --workspace                 # 155 offline tests
cd crates/chepi-daemon/ui && npm run check
```

- Most unit tests are inline (`#[cfg(test)]`) next to the module they cover;
  cross-crate integration tests live in each crate's `tests/` directory.
- Live provider tests are marked `#[ignore]` and only run when a real key
  is present (see `crates/chepi-provider/tests/live_openrouter.rs` for the
  environment knobs). Never commit keys; the test suite must pass offline.
- Test names are full sentences describing the behavior they pin.

## Running the daemon locally

```sh
CHEPI_TOKEN=dev ./target/debug/chepi-daemon
```

State lives in `~/.local/state/chepi/` (SQLite database, transcripts, keys).

## Conventions

- **Branches and PRs**: one branch per work unit (`feat/<name>` or
  `fix/<name>`), PRs target `main`, commits follow
  [Conventional Commits](https://www.conventionalcommits.org).
- **Scope**: keep PRs reviewable — one behavior or fix per PR, tests and
  docs in the same PR as the behavior they cover.
- **Language**: code, comments, identifiers, commit messages and docs are in
  English.
- **Architecture rule**: dependency direction is always inward —
  `daemon → runtime/provider/… → port → core`. `chepi-core` stays pure (no
  IO, no deps); adapters implement the traits in `chepi-port`.
- **Credentials**: never in the database, logs, `Debug` output, or test
  fixtures. Only through the `KeySource` port.
- **No TODO comments**: file an issue instead.

## Licensing

Unless you state otherwise, any contribution intentionally submitted for
inclusion will be dual-licensed under [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE), at the option of the repository maintainers.
