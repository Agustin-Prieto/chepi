# provider-connections — chepi build-order step 3 (real providers + SSE)

Design source: `design.md` §6 (provider.rs: provider connections → strands
Model), §8 (providers and credentials), §10 step 3 and test strategy.
Branch: `feat/provider-connections` (from `main`).

## Specs

### S1 — Step 3 delivers a first real conversation
> | 3 | Provider connections (OpenRouter via openai feature, custom Model for
>   the rest) + SSE streaming | first real conversation |

A bot whose brain is an OpenRouter connection holds a full conversation
through `StrandsRuntime`, with real streaming deltas mapped to chepi events.

### S2 — Provider connections become strands Models
> ├── provider.rs    chepi provider connections → strands Model:
> │                    OpenRouter/OpenAI-compatible via the openai feature
> │                    (Chat Completions + base_url), Anthropic via its
> │                    feature, anything else (Nan, Google) as a small custom
> │                    Model impl (spike: ~30 lines).

`chepi-provider` builds a `strands::models::Model` from a stored provider
connection: OpenRouter and any OpenAI-compatible endpoint through the
`openai` feature (Chat Completions + `base_url`), Anthropic through its
feature. A connection type that maps to no shipped provider is rejected
with a clear error.

### S3 — Credentials come from the keychain, never env files or logs
> - Credentials in the OS keychain (`keyring`), fallback to `0600` file.
>   Never returned by the API, never logged.

Keys are read through a `KeySource` port (OS keychain with `0600`-file
fallback); no credential is ever stored in the database, returned by the
API, written to logs, or embedded in Debug output (strands redacts
credential headers in Debug for the OpenAI client; chepi keeps its own
types credential-free).

### S4 — Deterministic provider tests, no network
> | Provider contracts | each client against recorded fixtures |
>   recorded JSON, no network |

OpenRouter/OpenAI-compatible wiring is tested against recorded JSON
fixtures (request shape and base URL asserted; no network). A scripted
local HTTP responder may serve as the endpoint for one integration test of
the full path (connection → Model → deltas → chepi events).

### S5 — Streaming deltas map to chepi events
> └── stream.rs      strands AgentStreamEvent → chepi SSE events
>                     (message.delta, tool.started, …).

`message.delta` events carry the streamed text; the mapping is asserted
with the real provider path (fixture/responder), not only with MockModel.

### S6 — The brain decides the model
> | **Brain** | provider connection + model + params for one bot |

`Brain` (connection id + model + params) resolves to a configured Model
with the connection's base URL and key; temperature/max_tokens flow from
the brain's params.

## Tasks

- [x] T1 — S3 — `KeySource` port in chepi-port (keychain via `keyring`,
  `0600` file fallback) with fakes; no credential in Debug/logs, with tests — ae103f4
- [x] T2 — S2 — chepi-provider: connection record → `strands` Model
  (OpenRouter/OpenAI-compatible via `openai` feature, Chat + base_url;
  Anthropic feature) with rejection tests for unmapped types — f325fe0
- [x] T3 — S6 — Brain → configured Model (model id, temperature, max_tokens
  from brain params) with tests — f325fe0
- [x] T4 — S4 — recorded-fixture tests for the OpenRouter request shape
  (URL, auth header presence, body), no network — f325fe0
- [x] T5 — S1, S5 — integration: scripted local HTTP responder → connection
  → Model → StrandsRuntime → chepi events with real deltas asserted — f325fe0
- [x] T6 — S1 — first real conversation, over an OpenAI-compatible endpoint
  (Nan, `https://api.nan.builders/v1`, model `glm5.3-flash`) via
  `ConnectionKind::OpenAiCompatible` and a `FileKeySource` key (devbox has no
  secret service): `live_openai_compatible.rs`, `#[ignore]`d without a key,
  env-knobbed (`CHEPI_LIVE_BASE_URL/MODEL/ACCOUNT`) so it covers any
  OpenAI-compatible endpoint — 89bddbe. Two turns, non-empty real replies:
  «Ping.» / «*pong*... the echo bounces back».

## Log

- L1 (user, verbatim): «dale» (approving the start of build-order step 3).
- L2 (context): spike proved the `openai` feature path compiles
  (`OpenAIApi::Chat` + `OpenAIClientConfig.base_url("https://openrouter.ai/api/v1")`
  + `api_key(..)`); no live key on this devbox yet — S3 supplies it via the
  keychain.
- L3 (feature branch): `feat/provider-connections` off `main` (after PRs
  #1–#3 merged: steps 1–2 in main).
- L4 (evidence): worker `mxpa704s-4-j9on` implemented T1–T5; parent re-ran
  `cargo test --workspace` → 78 passed, 0 failed, 1 ignored (live), 0
  warnings. Commits ae103f4 (core/port seams) and f325fe0 (provider).
  Review of the docs commit 297e09d: approved, tier low, no lenses
  (non-executable).
- L5 (deviation, disclosed): T1's tests were written together with the
  implementation — no RED run observed for keys.rs, only GREEN (16/16).
- L6 (closed): T6 ran against Nan instead of OpenRouter — the owner's key is
  an OpenAI-compatible Nan key (`https://api.nan.builders/v1`), installed by
  the owner at `~/.local/state/chepi/keys/openai-compatible/default` (0600).
  The OpenRouter live test stays for whenever an OpenRouter key exists.
  `cargo test --workspace` with T6: 79 passed, 0 failed, 2 ignored, 0 warnings.
- L7 (evidence): T6 delta (89bddbe + d07eae3) reviewed natively
  (lineage review-68fff407a2cb3363, escalated item 2, lenses
  risk+reliability): approved, authority burned. Non-blocking advisory
  findings, later work: (1) skip guard treats every key-read error as
  "not installed" — a 0600-permission or I/O failure reads as a benign
  skip; (2) HOME unwrap panics bare in an env without HOME; (3) turn
  unwraps give opaque panics instead of turn-numbered assertions;
  (4) CHEPI_LIVE_BASE_URL sends the credential wherever the env names
  (harmless today: #[ignore]d, same user owns the key and the env).
