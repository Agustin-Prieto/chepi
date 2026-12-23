# Runtime architecture: store transactions, panic isolation, port boundary

## Specs

- S1 (Store transactions): `chepi-store` gains a `with_tx` path
  (`TransactionBehavior::Immediate`) and every repo method is refactored
  into an internal `*_on(conn: &Connection, …)` helper with the public
  method delegating via `with_conn`. `std::sync::Mutex` is non-reentrant:
  no public repo method may call another public method while holding the
  lock. Existing single-statement writes keep their signatures and
  behavior (160 tests stay green, including the direct-seed `start_work`
  tests: `start_work` itself stays unchanged).
- S2 (Atomic work start): a composite `Store` method (the `start_work_run`
  boundary) makes check-then-act atomic inside one transaction:
  running-work check + `start_work` + `ensure_chat` + user timeline
  message commit together. A concurrent duplicate start for the same bot
  fails exactly once (test: two threads/sequential interleaved calls, one
  succeeds, one gets the conflict error; no partial rows from the loser).
  Transcript file append stays outside the DB transaction (best-effort
  after commit, unchanged failure semantics).
- S3 (Atomic finish/fail): `finish_run` and `fail_run` write
  insert_run + append_message (+ put_chat for chat) + set_work_status in
  one transaction, committed before any SSE/hub send. Tests keep passing
  (immediate visibility after the sync call).
- S4 (Atomic bus delivery): `bus::deliver` runs peer/caterva checks, busy
  check, guard measurements, `insert_bus_message` and the target work
  start in one transaction: either the bus row AND the target work land,
  or neither (test: on a delivery failure after the guards, no bus row
  remains — this changes today's behavior where the row survives a
  failed start; the existing busy test asserting empty `list_bus_messages`
  stays green).
- S5 (Panic isolation): a panic inside the spawned run task no longer
  wedges the work `Running` forever: the spawn wraps the loop in
  catch_unwind (or JoinHandle error handling) and routes it to `fail_run`
  with a panic-naming error. Test: a model seam that panics inside the
  run produces `work.finished` failed + `WorkStatus::Failed` in the store,
  and the bot can start a new run afterwards.
- S6 (Port boundary, scoped): `chepi-daemon` stops depending on strands
  types directly where a cheap seam exists: `DaemonState.storage` and the
  `ping` connection test move behind `chepi-runtime`-exposed wrappers
  (the daemon's `Cargo.toml` drops the direct `strands` dependency if no
  other use remains). Not in scope: redesigning `ModelSeam`/`RuntimeDeps`
  beyond what removing those two direct uses requires; `AgentRuntime`
  sync trait stays as is (documented follow-up in the Log).
- S7 (Typed ids where cheap): `decisions: HashMap<String, PendingDecision>`
  keyed by the store's `QuestionId`; `RunRecord.origin` stays `Option<String>`
  (runs table is free-text origin by design — documented, not changed).

## Tasks

- T1 (S1): store `with_tx` + `*_on` refactor — inline — commit
- T2 (S2, S3): composite atomic start/finish/fail — inline — test-first
  (duplicate-start conflict test RED first) — commits
- T3 (S4): atomic bus delivery — inline — test-first (rollback test) —
  commit
- T4 (S5): panic isolation in the run task — inline — test-first (panic
  model test) — commit
- T5 (S6, S7): port boundary wrappers + typed decision keys — inline —
  commits
- T6: PR base `main` (after CI green), user merges; native review per RDD
  on the merged candidate if the tool allows it by then

## Log

- L1 (2026-12-22, user, verbatim): «listo merge» (package 2 merged as
  3a863b0; package 3 starts per the approved order)
- L2 (2026-12-22, explorer evidence, mxyyzh0q-2-34ci): store.rs:41-106
  (Mutex<Connection>, with_conn, poison recovery); every repo write is
  single-statement except append_transcript (works.rs:169-191, file+DB);
  the races are daemon sequences: chat.rs:106-199 (start_work_run),
  chat.rs:427-474 (fail_run), chat.rs:480-552 (finish_run),
  bus.rs:34-126 (deliver); rusqlite 0.44.0 Transaction API available
  (Deref to Connection). Sensitive tests: busy_timeout test
  store.rs:1061-1083, direct-seed start_work (daemon.rs:1564, :2088-2094),
  immediate-visibility assertions (daemon.rs:2012, :2386, :2562), denial
  no-row assertions (daemon.rs:2488-2510).
- L3 (scope note): `answer_question`/`persist_tool_trust`, sweep and
  scheduler races are follow-ups, not in this package (keep the PR
  reviewable).
