# chepi step 6 — usage ledger, Activity, work transcript

Build-order step 6 from design.md §10: **v1 complete** — real usage numbers
in the ledger, the Activity screen (today's usage, recent runs, audit log)
and the read-only work transcript view.

## Specs

- **S1 (usage ledger, §7/§8):** the `usage` table is at call granularity;
  `runs`, `usage` and timeline `messages` rows carry the run's tokens.
  "Usage: tokens and cost per call when the provider reports it (OpenRouter
  returns cost per response); CLI runtimes report `usage` in their JSONL."
  The runtime reports what the model reports: tokens from the strands
  `Usage` on each model call (`input_tokens`, `output_tokens`); cost stays
  0 unless a provider reports it (strands exposes no cost).
- **S2 (timeline usage, §9):** "Timeline rows record their origin (`chat` |
  `routine` | `work`), the work transcript pointer, and the usage of the run
  that produced them." A finished work carries its usage summary on
  `work.finished`.
- **S3 (Activity screen, §9):** "activity (today's usage, recent runs,
  audit log)" per artboard `design/chepi-shell/08-activity.html`: today's
  usage headline (total, tokens in/out, runs), recent runs table (time,
  bot, trigger, out, cost, outcome), audit log today, contextual tabs
  `By bot` / `Periods`.
- **S4 (work transcript, §9):** "work transcript (read-only projection of
  one JSONL run, per-call usage)". Reachable from the timeline work card
  (the «View transcript» link) and from Activity's runs: header with work
  id/origin/bot/started/duration/runtime/computer/usage, the steps list
  projected from the transcript JSONL, and the run usage panel with
  provider calls (per-call tokens) and totals. `GET /api/works/:id` serves
  the record + transcript; `started_at` is filled from the store.
- **S5 (Connections screen, §9 v1 list):** "connections by type" per
  artboard `07-connections.html`: the registered connections grouped,
  each with a Test button (`POST /api/connections/:id/test`), and an add
  form (`POST /api/connections`) — the key goes to the KeySource, never
  the DB. The rail footer `Connections` and `Activity` links open these
  screens.
- **S6 (API surface additions, additive to §9):** `GET /api/runs` returns the
  recent runs (newest first) with bot, work, origin, model, tokens, cost,
  started/finished and outcome; `GET /api/works` fills `started_at`;
  `GET /api/works/:id` returns `started_at` and the run usage.
- **S7 (definition of done, §10):** "v1 complete" — live on the DevBox: a
  chat shows real token usage in the rail footer, the Activity screen and
  the transcript view.

## Tasks

- [x] T1 — S1,S2,S6 — daemon+runtime+store: usage from the model calls
  into the ledger (runtime event, daemon accumulation, transcript usage
  rows, runs/usage/messages with real tokens), `GET /api/runs`, work
  `started_at` + usage in the work JSON; tests with `MockTurn::with_usage`
  — worker mxsf77yn — acc3971
- [x] T2 — S3,S4,S5 — SPA: Activity screen, work transcript screen
  (per-call usage), Connections screen, wire the dead rail/card links —
  worker mxsf77yx — daee208
- [x] T3 — S7 — live: rebuild + restart the daemon, chat against Nan, see
  tokens in the footer/Activity/transcript — inline (L4)
- [ ] T4 — review + PR

## Log

- L1 (user, verbatim): «mergeado» (PR #7 merged; go-ahead for step 6 per
  the agreed build-order flow).
- L2 (context): main at cb64442 has steps 1–5 (123 passed + 2 ignored);
  the ledger tables exist (usage, runs, messages) but every run records
  `Usage::default()` — the runtime never reports usage yet; strands 0.1
  exposes per-model-call usage in `ModelStreamEvent::Metadata(
  ModelMetadataEvent { usage })` and the invocation total in
  `AgentResult::invocation_context().usage()`; `GET /api/usage`,
  `GET /api/audit`, `GET /api/works/:id` (record + transcript) exist;
  the SPA has no Activity/transcript/Connections screens yet (rails
  footer links are dead).
- L3 (branch): `feat/usage-activity-transcript` off `main` (cb64442).
- L4 (evidence, T3 live): release daemon rebuilt with step 6 and
  restarted; chat against Nan (glm5.3-flash) through POST
  /api/bots/engineer/chat → /api/usage?period=today shows tokens_in 39,
  tokens_out 437, runs 2 (this chat + the earlier routine run); GET
  /api/runs newest row carries origin chat, model glm5.3-flash,
  started/finished ISO and outcome ok; GET /api/works/w-1797564802-1 has
  started_at, finished_at, usage {tokens_in 39, tokens_out 437, cost 0}
  and the transcript carries the per-call usage row. Suite: 127 passed,
  0 failed, 2 ignored, 0 warnings; svelte-check 0/0.
- L5 (evidence): independent verifier (gentle-ai-verify
  mxsfp8t2-e-77mf) PASS: connection key only in the POST body (password
  field, cleared on success, never displayed), runs/works APIs carry no
  credentials, migration 0002 probed on a genuine v1 DB (upgrade +
  row survival + idempotent), usage flow probed (multi-call sum equals
  run row and transcript; failed run keeps accumulated usage), suite
  127 passed + 2 ignored, 0 warnings, screens and links wired. Two
  advisories: key stays in the masked field on a failed submit; the
  transcript header origin falls back to "Work" because GET
  /api/works/:id does not send `origin`.
- L6 (evidence): native review of the step-6 candidate (lineage
  review-cfa54b9da2b1f102, escalated item 2, lenses risk/resilience/
  readability/reliability): APPROVED and acknowledged (authority
  burned). No CRITICAL/BLOCKER. 11 advisories recorded as follow-ups:
  finished_at derived from works.updated_at (same-clock drift risk),
  TranscriptScreen reads status/text at the wrong level so a failed run
  ends with a green "Run done" and successful runs get a spurious
  trailing step (R3-transcript-finished-outcome, the notable one),
  loadWork stale-response race (no request guard), failed per-call
  usage insert dropped after accumulation (ledger vs run divergence,
  R4-001), audit "today" filtered client-side vs server window,
  activityLoaded dead state, work_status_from duplicate parser.
  First capture: the resilience lens payload was rejected at admission
  (incomplete JSON); fresh STATUS reoffered the slot and the group
  re-captured cleanly.
