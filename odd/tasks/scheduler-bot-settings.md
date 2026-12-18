# chepi step 5 — bot settings, routine scheduler, toggles

Build-order step 5 from design.md §10: bot settings screen, the routine
scheduler that fires due routines unattended, and the on/off toggles.

## Specs

- **S1 (routine semantics, §3/core):** a `Routine` is a scheduled job on a
  bot with an on/off toggle independent of the bot's `enabled` flag:
  "Routines have their own on/off toggles, independent of it." — "A
  disabled routine is never due; an enabled one that never ran is due
  now; otherwise it is due exactly when the cadence interval has
  elapsed since the last run" (`chepi-core/src/routine.rs`).
- **S2 (a routine fires, §5):** "1. Scheduler tick (state in SQLite)
  sees a due routine → `Trigger::RoutineFired`. 2. Same pipeline, but
  decides `Work` (own session). 3. Result appears in the bot's timeline
  with a «Routine · 08:00» badge and a link to the work transcript."
- **S3 (persistence, §7):** the `routines` table exists; the scheduler
  updates `last_run` when a routine fires; timeline rows record origin
  `routine`; a work transcript pointer and per-run usage are kept.
- **S4 (API surface, §9):** `PATCH /api/routines/:id` (toggle; and
  cadence/edit), plus `GET /api/routines?bot=…` and `POST /api/routines`
  so the shell can list and create routines. Routines survive restarts;
  a routine never fires when its bot is disabled or has no brain.
- **S5 (shell, §9):** bot settings screen — "bot settings (persona,
  brain, tools with `auto|ask|deny`, routines)" per artboard
  `design/chepi-shell/04-bot-settings.html`; sidebar tab `Routines`
  (toggles) replaces the read-only placeholder; a fired routine shows
  its result in the timeline with a `Routine · HH:MM` origin badge and a
  transcript link (the existing `WorkCard` handles non-chat origins).
- **S6 (definition of done, §10):** "Runs on the DevBox at the end: first
  unattended job" — a routine fires on its own cadence, without a human
  typing, and its result lands in the bot's timeline.
- **S7 (test strategy, §10):** "Core unit | bus guards, limits, routines,
  workflows | pure, no IO" · "Runtime integration | bindings |
  strands::testing::MockModel + FakeComputer" — daemon tests keep every
  dependency faked.

## Tasks

- [x] T1 — S1,S2,S3,S4 — chepi-daemon: scheduler (tick loop over the
  store, `is_due` on the injected clock, fires the run pipeline as a
  routine Work with origin `routine`, updates `last_run`), REST
  `GET/POST /api/routines` + `PATCH /api/routines/:id` (replacing the
  501), SSE events with origin; tests with fakes — worker mxsdhinn — 6241a85
- [x] T2 — S5 — SPA: bot settings screen per artboard 04 (persona, brain
  + model picker, tools with auto/ask/deny, routines), sidebar Routines
  tab with toggles + add; timeline routine badge — worker mxsdhinu — 41d5c15
- [x] T3 — S7 — e2e: a routine fires on the fake clock, its events land
  in order and the timeline row has origin routine — covered by the T1
  worker's `a_due_routine_fires_and_persists_origin_routine_rows` (6241a85)
- [ ] T4 — S6 — live: first unattended job on the devbox — inline with
  the owner

## Log

- L1 (user, verbatim): «mergeado» (PR #6 merged; go-ahead for step 5 per
  the agreed build-order flow).
- L2 (context): main at 4777b23 has steps 1–4 (118 passed, 2 live tests
  ignored); the `routines` table and repo already exist
  (put/get/list_routines); `chepi-core::routine::Routine::is_due` is
  the cadence rule; `PATCH /api/routines/:id` currently answers 501;
  the SPA Routines/Usage tabs are read-only placeholders; the daemon
  runs on the devbox at https://devbox.tail847dc8.ts.net/.
- L3 (branch): `feat/scheduler-bot-settings` off `main` (4777b23).
- L4 (evidence): T1 (6241a85, daemon scheduler + routines REST) and T2
  (41d5c15, bot settings screen + Routines tab + Routine badge). Suite:
  123 passed, 0 failed, 2 ignored, 0 warnings; svelte-check 0/0, build ok.
  Routine JSON: {id, bot_id, label, enabled, every_secs, last_run}.
  T3 e2e covered by T1's tests. Known gaps: bot_json does not echo
  instructions/tools (settings screen seeds them blank, dirty-tracking
  avoids accidental wipes); store lacks list_all_routines (daemon
  iterates bots); GET /api/routines?bot=<unknown> returns [].
- L5 (evidence, T4 live): release daemon rebuilt with the scheduler and
  restarted on the devbox (state dir ~/.local/state/chepi). Routine
  r-1797562836-1 created via POST /api/routines for bot engineer
  ("Decime la hora actual y una frase corta de buenos días.", every_secs
  3600, last_run null). Within the 15s tick it fired unattended:
  last_run = 1797562845, work w-1797562845-1 done, transcript written
  with a real Nan (glm5.3-flash) reply. SPA served with the step-5
  build (index-BtHUgVob.js: bot settings + Routines tab).
- L6 (evidence): native review of the step-5 candidate (lineage
  review-3e1e890a83696d50, escalated item 2, lenses risk/resilience/
  readability/reliability): APPROVED and acknowledged (authority
  burned). No CRITICAL/BLOCKER; 15 advisories recorded as follow-ups:
  every_secs has no server-side minimum-frequency guard (every_secs=1
  fires every tick — runaway paid cost; consider a floor, e.g. 60s);
  scheduler patch lost-update race (last_run write clobbers a
  concurrent PATCH toggle); fire-then-record last_run (crash/failed
  write re-fires the routine); start_work_run errors swallowed with no
  log; MissedTickBehavior::Burst on the tick interval (prefer Skip);
  routine id r-<secs>-<n> collision across restart in the same second;
  SPA: routines refetch loop while settings/sidebar mounted (loading
  flag read inside the effect), global routinesLoading starves a
  second bot, addRoutine no in-flight guard + double fetch, workdir
  only dirty inside computerDirty, persona/tools not echoed by
  bot_json (form reseeds blank), WorkCard routine badge can never show
  the HH:MM time (work.finished carries no `at`).
