# UI/DX cleanup

## Specs

- S1: The SPA's tool catalog matches the runtime registry exactly: the
  settings screen offers exactly `fs_read`, `fs_write`, `fs_list`, `exec`,
  `send_to_bot` with accurate one-line descriptions (from
  `chepi-runtime/src/engine.rs`'s registry), not the aspirational list
  (`fs`, `http`, `web_fetch`, `library`, `ask_user`) that silently
  registers nothing. The catalog is defined once (a shared constant in
  `lib/`) and any other surface that lists tools uses it.
- S2: SSE robustness: frames are parsed tolerating CRLF line endings
  (`\r\n\r\n` separators as well as `\n\n`); the 401 branch uses the same
  exponential backoff as the normal path (no fixed 1 s loop). Tests stay
  deterministic: no test depends on real timing beyond what exists.
- S3: `api.ts`: every request goes out with an `AbortSignal.timeout`
  (constant, documented; 15 s) and on a non-OK response the server's
  `{"error": …}` body — when present — becomes the `ApiError` message
  instead of a bare `METHOD path → status`.
- S4: The chat surface surfaces `lastError` (or equivalent) when a send
  fails, so a failed send never looks delivered (audit L5: only
  Connections/BotSettings/CreateBot render errors today).
- S5: `store.svelte.ts` (882 lines) is split by concern into modules
  under `lib/` (e.g. parsers, SSE application, actions per screen), with
  `AppStore` re-exporting the same public surface — no component imports
  change beyond the store module itself; `svelte-check` passes.
- S6: A `chepi-test-support` workspace crate (or a shared test module
  under an existing crate if a new member is overkill — decide at
  implementation) deduplicates `Scratch` (5 copies) and `wait_until`
  (4 copies) used across daemon/store/provider tests; the suites stay
  green and no helper remains duplicated.

## Tasks

- T1 (S1): tool catalog shared constant + BotSettingsScreen — inline —
  commit
- T2 (S2, S3): SSE CRLF + 401 backoff; api timeout + error body —
  inline — commit
- T3 (S4): failed send visible in chat — inline — commit
- T4 (S5): store split — inline — commit
- T5 (S6): test helpers deduplicated — inline — commit
- T6: PR base `main`, CI green, user merges

## Log

- L1 (2026-12-23, user, verbatim): «el ultimo mensaje me equivcoque de
  agente jeje. listo el merge del pr 14» (package 3 merged as bf2d713;
  package 4 starts per the approved order 1→2→3→4)
- L2 (2026-12-23, re-verified audit findings on main bf2d713): tool
  catalog drift (BotSettingsScreen.svelte:26-30 vs engine.rs:161-165);
  SSE 401 fixed 1 s (sse.ts:49,60,65) + `\n\n`-only split (sse.ts:74-78);
  api.ts no timeout, discards error body (api.ts:27-37); store.svelte.ts
  882 lines; Scratch/wait_until duplicated across test files. Out of
  scope (follow-ups): a11y fixes (aria ids, focus trap, autoscroll) and
  the UI tests tooling — kept separate to stay reviewable.
