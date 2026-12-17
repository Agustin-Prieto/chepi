# chepi step 4 — API + shell UI

Two-line header: build-order step 4 from design.md §10 — the chepi-daemon
(axum REST + SSE, bearer token) plus the static Svelte shell from
`design/chepi-shell/01`, so the owner can chat with a bot in the browser.

## Specs

Numbered from design.md, quoted verbatim where they are this step's contract.

- **S1 (persistence, §7):** "SQLite (WAL). Tables: `bots`, `catervas`,
  `connections`, `chats`, `messages`, `works`, `runs`, `routines`,
  `questions`, `usage`, `audit_log`." · "Migrations versioned in
  `chepi-store`." · "Work transcripts stored as JSONL (one file per work
  under the state dir); the DB keeps pointers and index fields." ·
  "`bots` carries `enabled` and `color`; `running` is derived from running
  works, never stored." · "Timeline rows record their origin (`chat` |
  `routine` | `work`), the work transcript pointer, and the usage of the
  run that produced them." · Connections never store key material (§8).
- **S2 (daemon + API, §9):** "Static SPA (TypeScript + Svelte + Vite)
  served by the daemon at `/`; API under `/api/*`; SSE under
  `/api/events`." · "Auth: single bearer token (config), suitable for
  personal/tailnet use." · API surface: `GET /api/state` (bots with
  status, catervas, running works, usage today), `POST /api/bots`,
  `PATCH /api/bots/:id`, `POST /api/bots/:id/chat`,
  `POST /api/questions/:id/answer`, `GET/POST /api/connections`,
  `POST /api/connections/:id/test`, `GET /api/works?status=running`,
  `GET /api/works/:id`, `GET /api/usage?period=today`, `GET /api/audit`.
  `PATCH /api/routines/:id` waits for step 5 (routines are read-only in
  the shell for now).
- **S3 (SSE events, §9):** `/api/events` emits `message.delta`,
  `message.done`, `tool.started`, `tool.finished`, `question.created`,
  `question.answered`, `work.started`, `work.finished`, `usage.updated`,
  `bot.status`. "After a reconnect the client re-reads `GET /api/state`."
- **S4 (shell, §9):** dark-first, three headerless zones: left rail
  264 px (search first, bots by caterva with `+`, status dots, footer with
  today's usage + Connections/Activity links); main column (bot identity
  line inside the scrolling timeline, message/tool/permission cards,
  composer with brain chip); right sidebar 300 px with tabs
  `Status`/`Routines`/`Usage`. "Narrow screens (≤ 1120 px): the right
  sidebar hides; the left rail becomes a drawer (`min(292px, 84vw)`)
  opened from a floating button in the top-right corner, closed by
  backdrop, `Escape` or choosing a bot, and inert while closed."
- **S5 (step-4 screens, §10 + §8):** "chat, create bot, timeline, model
  picker." Model picker: "lists the models of *its* provider connections
  (search by name/id/provider, grouped by provider, custom id last)".
- **S6 (test strategy, §10):** "End-to-end | API → core → runtime | SSE |
  daemon with all fakes."
- **S7 (definition of done, §10):** "Runs on the DevBox at the end:
  chat in the browser" — a live conversation with a bot whose brain is
  the Nan OpenAI-compatible connection, through the daemon, from the
  browser.

## Tasks

- [x] T1 — S1 — chepi-store: WAL sqlite, versioned migrations for the 11
  tables, repos over chepi-core types, JSONL transcript writer under the
  state dir, `running` derived — worker mxqhqaj5 — de37335
- [x] T2 — S2,S3 — chepi-daemon: axum, bearer-token auth, REST surface,
  SSE hub with the 10 events, wiring store+runtime+provider+questions;
  tests with all fakes — worker mxqi2tod — b48cdcb
- [x] T3 — S4,S5 — SPA in `crates/chepi-daemon/ui`: Vite+Svelte+TS, shell
  per `01-caterva-rail`, chat+timeline, create bot, model picker, drawer
  — worker mxqhqaje — 22464e4
- [x] T4 — S6 — e2e: daemon with all fakes — API → core → runtime → SSE
  — inline — HEAD
- [x] T5 — S7 — live chat in the browser (Nan) — inline with the owner

## Log

- L1 (user, verbatim): «listo» (PR #5 merged; with it, the go-ahead for
  step 4 per the agreed build-order flow: one branch + PR per step, the
  owner merges).
- L2 (context): steps 1–3 are in main (79 passed, 2 live tests ignored
  by default); `chepi-store` and `chepi-daemon` are empty skeletons; the
  accepted shell design lives in `design/chepi-shell/01-caterva-rail.html`
  (+ artboards 04–06 for reference screens); the live credential is the
  Nan OpenAI-compatible key at
  `~/.local/state/chepi/keys/openai-compatible/default` (0600).
- L3 (branch): `feat/api-shell-ui` off `main` (14a5276).
- L4 (evidence): workers landed T1 and T3. T1 store (de37335): 17
  offline tests, migration idempotency, no key material in the DB,
  questions open→answered matching runtime's Decision. T3 SPA
  (22464e4): npm run build + svelte-check 0/0, dist/ gitignored
  (daemon will serve the build from a configured dir). Parent re-ran
  the suite: 96 passed, 0 failed, 2 ignored, 0 warnings.
- L5 (evidence): T1+T3 exceeded the reviewer context budget as one
  candidate (lens_context_budget_exceeded); reviewed as two chained
  slices. Store slice (lineage review-ff06a4f6b33ae57a, lenses
  risk+reliability): APPROVED; advisories — no busy_timeout on the
  sqlite connection (two writers race to a busy error), migration
  runner has no ROLLBACK on the error path, answer_question can
  overwrite an already-answered decision (no `decision IS NULL`
  guard), transcript JSONL append and DB line-count bump can drift on
  crash/retry, HOME fallback to cwd for the state dir, list_works
  orders by TEXT id (lexicographic, not creation order), several
  error paths untested. SPA slice (lineage review-fff05af22cccd7c5,
  lenses risk+reliability): APPROVED; advisories — ?token= adoption
  persists unconditionally (shared-link token clobber), 401 SSE retry
  loop at fixed 1s (no backoff while the prompt is open), SSE parser
  splits on \n\n only (CRLF-framed events never applied), sync reply +
  first delta can duplicate content, failed chat send renders as
  delivered (lastError never shown on the chat surface), autoscroll
  keys on entries.length only (stops tracking during streaming), no
  request timeout (sending stuck forever on a hang), instruction byte
  cap shown but not enforced client-side, no UI tests (T4 covers e2e),
  tool status cast unvalidated. All non-blocking; disposition: follow-ups.
- L6 (evidence): worker mxqi2tod landed T2 (b48cdcb, 3195 lines). 17
  daemon tests (5 lib + 12 integration with fakes; full suite 113
  passed, 0 failed, 2 ignored, 0 warnings). Binary smoke: 401 without
  token, 200 with, SSE via ?token=, routines 501. Question ids remapped
  daemon-unique (runtime restarts its counter per run). JSON deltas vs
  the SPA's guesses: works.started_at null (store doesn't expose
  created_at — follow-up), Connection.models derived from bots' pinned
  models, provider carries the wire kind, tool cards carry name/id/ok
  only, SSE payloads carry `type` in the data plus the event: field.
  Usage rows/events exist but stay 0 until runtime usage surfaces
  through RuntimeEvent (follow-up).
- L7 (evidence): native review of the T2 slice (lineage
  review-35af1176f6ddb36a, lenses risk/resilience/readability/reliability)
  found 4 candidate-caused CRITICAL findings; correction applied in
  aafd77e (R3-01 LocalComputer path validation, R3-02 workdir PATCH 400,
  R3-03 startup sweep module, R4-01 question-sink deny-on-failure;
  suite 117 passed + 2 ignored). The correction-plan capture slot is
  blocked by a gentle-ai 5.0.0 defect (capture-binding-rejected: the
  offered binding's expected_revision != authority revision); reported
  as an occurrence on Gentleman-Programming/gentle-ai#6360. Review
  authority preserved in correction_required; resume via native STATUS
  after a fixed release.
- L8 (evidence): second native review of the T2 slice over the corrected
  candidate (lineage review-2bceb7c1f39ebbdb, escalated item 2, lenses
  risk/resilience/readability/reliability): one new CRITICAL found
  (question ids q-<n> collide with persisted questions across restarts),
  fixed in 25d17a8 (ids now embed unix seconds like work ids); targeted
  validator approved the fix; review APPROVED and acknowledged
  (authority burned). Non-blocking advisories recorded in the closure
  (31 findings; highlights: start_chat check-then-act guard, no panic
  isolation in the run task, exec not confined to the computer root,
  no single-instance guard on the state dir, constant_time_eq comment
  overclaims, ?token= percent-decoding, PATCH partial brain wipe,
  tools non-array silent empty). All follow-ups, none blocking.
- L9 (evidence): T5 live run — daemon (release build) on 127.0.0.1:8787,
  tailscale serve → https://devbox.tail847dc8.ts.net/. Nan connection
  (openai_compatible, api.nan.builders/v1, account default) created via
  POST /api/connections; bot "engineer" (glm5.3-flash) via POST /api/bots;
  POST /api/bots/engineer/chat through the production wiring (FileKeySource
  fallback key) returned a real Spanish reply. SPA served at / (title
  chepi); ?token= bootstrap URL handed to the owner for the browser.
- L10 (evidence): T4+docs slice reviewed (lineage
  review-a38787521376e4c6, lens reliability): APPROVED and
  acknowledged. Two advisories (follow-ups): the e2e covers only the
  auto-policy happy path (no tool-failure/question-gated/failed-send
  scenarios at the wire level; audit assert is string-contains), and
  the SSE stop predicate can hang the test instead of failing if the
  terminal bot.status is dropped (needs a timeout wrapper). First
  reviewer run was refused at admission (multiple JSON objects); the
  slot was reoffered by fresh STATUS and re-captured cleanly.
- L11 (user bug report, verbatim): «algunas correcciones, las respuestas
  del bot se ven doble o hasta triple en el chat. Routines, Usage no
  estan desarrolladas, quedaron para otra fase? en el sidebar de status
  debajo de cada titulo agregar un margin bottom».
  Fixed in 25813e6: chat replies no longer duplicated (work.finished
  card skipped for finished chat turns; send() appends the sync body
  only when the stream added no assistant entry, reconciling by
  work_id), .panel[hidden] restores display:none so sidebar tab panels
  no longer stack under Status, sidebar h2 margin-bottom 7px -> 12px.
  Routines/Usage remain step 5/6 placeholders per design.md §10.
  Assess of the fix delta (base 73b5ee3, 62 lines): risk medium,
  reviewDue false (under_budget) — writer self-verification (svelte-check
  0/0, build ok) stands, no native review opened.
