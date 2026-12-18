# chepi shell UI

Static SPA (TypeScript + Svelte 5 + Vite) served by `chepi-daemon` at `/`
(build-order step 4, specs S4/S5 from `odd/tasks/api-shell-ui.md`).
Visual source of truth: `design/chepi-shell/01-caterva-rail.html`
(+ artboards 05/06 for the model picker and create-bot screens).

## Commands

```sh
npm install
npm run dev     # dev server; proxies /api to http://127.0.0.1:8787 (see vite.config.ts)
npm run build   # emits dist/ — what the daemon serves at /
npm run check   # svelte-check (strict TS)
```

## Auth (single bearer token)

- `src/lib/auth.ts` keeps the token in `localStorage` (`chepi.token`) and
  attaches `Authorization: Bearer <token>` to every call.
- On any 401 the app opens a small prompt to (re)enter the token and retries.
- A `?token=…` URL parameter is adopted once on boot and stripped from the
  address bar (handy for tailnet bookmarks).
- **SSE uses fetch-based streaming, not `EventSource`**, because `EventSource`
  cannot set the `Authorization` header (`src/lib/sse.ts`). The stream is
  reconnected with exponential backoff (1 s → 15 s) and every reconnect
  re-reads `GET /api/state` (S3).

## API contract (implemented by the daemon, T2)

REST: `GET /api/state`, `POST /api/bots`, `POST /api/bots/:id/chat`,
`POST /api/questions/:id/answer`, `GET /api/connections`,
`GET /api/works?status=running`, `GET /api/usage?period=today`.
SSE: `GET /api/events` with `message.delta`, `message.done`, `tool.started`,
`tool.finished`, `question.created`, `question.answered`, `work.started`,
`work.finished`, `usage.updated`, `bot.status`.

Payload shapes are parsed defensively (`src/lib/store.svelte.ts`), so missing
or differently-named fields degrade instead of throwing. Assumptions made
while T2 lands:

- `GET /api/state` → `{ bots, catervas, running_works, usage_today }`;
  bots carry `id, name, caterva_id, enabled, color, provider, model,
  computer, workdir, status?`; running works carry `id, bot_id, title?,
  started_at?`.
- `POST /api/bots/:id/chat` → `{ content }`; the reply arrives over SSE as
  `message.delta`/`message.done`. If the daemon answers synchronously with
  `{ message: { content } }` instead, that text is appended too.
- Question answers post `{ decision: 'allow_once' | 'always' | 'deny' }`.
- `GET /api/connections` → array of `{ id, name?, kind?, provider?, models? }`;
  only `kind === 'llm'` (or kind-less) connections feed the model picker,
  which lists each connection's `models` and always offers a custom id last.
- Event payloads are read flexibly (e.g. text under `delta`/`text`, tools
  under `tool`/root, questions under `question`/root).

## Scope notes / known limits of this step

- The timeline is **session-local**: this step's API surface has no
  messages-history endpoint, so past conversation is not reloaded when
  switching bots or refreshing. The identity line, streaming, tool cards,
  permission cards and composer are live.
- Rail footer links (Connections, Activity), attach button and work
  transcript links are dead by design for now.
- Routines/Usage sidebar tabs are read-only placeholders (routines: step 5;
  per-bot usage: step 6 ledger).
- No Rust changes: the daemon (T2) serves `dist/` at `/`.
