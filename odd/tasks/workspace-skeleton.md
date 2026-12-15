# workspace-skeleton — chepi build-order step 1

Design source: `design.md` §4 (crates, dependency direction), §5 (guards),
§3/§2 (bot, status, routine), §10 step 1 and test strategy.
Branch: `feat/workspace-skeleton`.

## Specs

### S1 — Step 1 delivers a workspace that passes `cargo test`
> | 1 | Workspace skeleton, core + ports + fakes, core tests | `cargo test` |

`cargo test` (and `cargo test --workspace`) run at the repo root must pass.

### S2 — Crates and what each one holds in this step
> │   ├── chepi-core/       pure domain: types, routine logic, bus guards,
> │   │                     limits, workflows. No tokio, no IO.
> │   ├── chepi-port/       traits: Provider, AgentRuntime, Computer, Ingress,
> │   │                     ToolSource. Plus fakes for tests.

The workspace contains the crates listed in `design.md` §4
(`crates/chepi-core`, `-port`, `-runtime`, `-provider`, `-computer`, `-relay`,
`-store`, `-ingress`, `-daemon`). Only `chepi-core` and `chepi-port` carry
real code in this step; the others are placeholders that compile
(`chepi-daemon` is the binary crate).

### S3 — Dependency direction
> Dependency direction, always inward:
> `daemon → runtime/relay/provider/computer/ingress → core ← port`.

`chepi-core` has no dependencies at all (no tokio, no IO, no third-party
crates). `chepi-port` depends on `chepi-core` only.

### S4 — Core guards (anti-loop)
> Guards are where the anti-loop lives: max depth of bot→bot chains, max turns
> per thread, rate limit per pair, max messages per bot per hour. Usage is
> measured and displayed (Activity) but never auto-enforced (owner's decision).

The core exposes one guard check taking the four measurements (chain depth,
turns in thread, messages per pair in the window, messages for the bot in the
hour) and returning a verdict that names which limit was hit. There is no
spend/usage guard.

### S5 — Routine: scheduled job on a bot with an on/off toggle
> | **Routine** | A scheduled job on a bot, with an on/off toggle |

A routine knows whether it is enabled and, given a `now`, whether it is due;
a disabled routine is never due.

### S6 — Bot status
> | **Bot status** | `enabled`/off plus `running` (a work in progress now) — drives the rail dot and pulse |

> - **Status (enabled / running):** a bot carries an `enabled` flag checked by
>   the core guards; `running` is derived (at least one work in progress),
>   never stored. Routines have their own on/off toggles, independent of it.

### S7 — Core tests are pure
> | Core unit | bus guards, limits, routines, workflows | pure, no IO |

Core unit tests exercise the guards, the limit constants, the routine logic
and the domain types without touching the filesystem, the network or a clock
that is not passed in as a parameter.

## Tasks

- [x] T1 — S1, S2, S3 — Cargo workspace skeleton with the nine crates — 860fabf
- [x] T2 — S2, S6 — `chepi-core` domain types (ids, Bot, Caterva, Brain,
  RuntimeKind, ComputerSpec, ToolBinding/PermissionPolicy, Trigger, Routine,
  ChatSession, Work, Question/Decision, Usage, AuditEntry, BotStatus) — 860fabf
- [x] T3 — S4, S7 — bus guards with tests — 860fabf
- [x] T4 — S5, S7 — routine due/toggle logic with tests — 860fabf
- [x] T5 — S2, S3 — `chepi-port` traits (Provider, AgentRuntime, Computer,
  Ingress, ToolSource) plus fakes for tests — 6aeb9c5
- [x] T6 — S1, S7 — `cargo test --workspace` green and dependency-direction
  check (core: no deps; port: core only) — 6aeb9c5

## Log

- L1 (user, verbatim): «perfecto, comencemos con el desarrollo, tenemos plan?»
- L2 (decision): Rust toolchain installed with rustup (`stable`, 1.100.1,
  user-level in `~/.cargo`) because the devbox had neither cargo nor rustc.
- L3 (decision): feature branch `feat/workspace-skeleton` off `main`.
- L4 (evidence): worker `mxoqnexo-2-mgv1` implemented T1–T6; parent re-ran
  `cargo test --workspace` → chepi-core 18 passed, chepi-port 6 passed, 0
  failed, 0 warnings; `cargo tree -p chepi-core -e normal` shows no deps and
  `cargo tree -p chepi-port -e normal` shows chepi-core only.
- L5 (commit): 860fabf holds T1–T4 (workspace + chepi-core, 833 authored
  lines — slice above the ~400-line target, recorded here), 6aeb9c5 holds T5
  (chepi-port traits + fakes).
- L6 (decision pending): guard boundary semantics are "deny when a
  measurement has reached its limit" (`>=`); worker flags this for owner
  confirmation.
