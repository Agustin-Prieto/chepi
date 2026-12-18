# chepi v2 — caterva + bot-to-bot bus

v2 from design.md §10 (caterva + bot-to-bot bus; service tools deferred by
the owner). The default peer graph comes from the caterva; a bot may send a
message to a peer through the bus guards already living in
`chepi-core::guards`.

## Specs

- **S1 (peers / caterva, §2–§3):** "Caterva | A group of bots: shared
  workspace, library, default peer graph" · "peers allowed bot-to-bot edges
  (defaults from caterva)". A bot's peers are the other members of its
  caterva; a message to a bot outside the caterva is denied by the bus guard.
- **S2 (a bot messages another bot, §5):** "1. A Work ends with
  `send_to_bot(other, …)` → `Trigger::BotMessage`. 2. Bus guards (same
  caterva? depth? rate?) → `Work` on the target bot. 3. The cycle closes only
  through core limits, never model goodwill."
- **S3 (`send_to_bot` tool, §6 tool families):** Conversation family
  (`ask_user`, `done`, `send_to_bot`): a bot with a `send_to_bot` binding
  (policy `auto|ask|deny`) can message a peer by named tool call; the tool
  returns a clear result to the model (delivered / denied with the limit
  name).
- **S4 (bus guards, §5):** "Guards are where the anti-loop lives: max depth
  of bot→bot chains, max turns per thread, rate limit per pair, max messages
  per bot per hour. Usage is measured and displayed (Activity) but never
  auto-enforced." The daemon measures the four values from stored bus
  messages and calls `chepi_core::guards::check(&BusMeasurements, &Limits)`
  (`Limits::default()` unless configured); a denial names the limit hit.
- **S5 (persistence, §7):** bus messages are stored (a new table) with
  sender, target, text, thread, depth and time, so the guards can count:
  chain depth (the depth of the chain the new message would extend),
  thread turns (messages in the target thread), pair rate (messages already
  exchanged by this pair in the current hour) and the sender's hourly cap
  (messages the bot sent in the current hour). A bot-triggered Work lands on
  the target bot's timeline with origin `bot`.
- **S6 (tests, §10):** fakes only: two bots in one caterva, A's run calls
  `send_to_bot` → target gets the Work and its reply lands in its timeline;
  each denial path (outside the caterva, chain depth, thread turns, pair
  rate, hourly cap); the runtime tool with a fake bus sink.
- **S7 (live):** on the devbox: two bots in one caterva, one is asked to
  message the other through `send_to_bot` and the peer answers.

## Tasks

- [x] T1 — S1–S6 — core+store+runtime+daemon: migration `bus_messages`,
  store counts for the four measurements, `BusSink` in `RuntimeDeps` +
  `send_to_bot` tool, daemon bus handler (peer check + guards + record +
  start the target Work with origin `bot`); tests with fakes — worker mxt9m326 — a3bfe9b
- [x] T2 — S5 — SPA: `send_to_bot` in the tool catalog; bot-origin work badge
  shows the sender — worker mxt9m32d — 31e14b9
- [x] T3 — S7 — live verification on the devbox — inline (L4)

## Log

- L1 (user, verbatim): «mergeado» (PR #9 merged, v1.5 complete) then «Solo
  caterca + bus ahora» — v2 scope: caterva + bus only, service tools
  deferred.
- L2 (context): main at 32f9e64 has v1.5 (139 passed + 2 ignored);
  `chepi_core::guards::{Limits, BusMeasurements, check}` and
  `Trigger::BotMessage` exist; the runtime has fs/exec tools and no
  send_to_bot; the daemon's RunOrigin is Chat|Routine only.
- L3 (branch): `feat/v2-caterva-bus` off `main` (32f9e64).
- L4 (evidence, T3 live): release daemon rebuilt with v2 and restarted;
  bot scout created in caterva home (same as engineer), both with a
  send_to_bot auto binding. engineer chat asked it to message scout:
  bus_messages row (engineer→scout, thread t-1797618792-1, depth 1), a
  scout Work started with run origin "bot" (runs: scout bot ok) and its
  transcript finished with «¡Estoy vivo, Engineer!». Schema v5; suite 155
  passed, 0 failed, 2 ignored, 0 warnings.
- L5 (evidence): native review of the v2 candidate (lineage
  review-41c63ed46bb23bee, escalated item 2, 4 lenses): APPROVED and
  acknowledged (authority burned). No CRITICAL/BLOCKER; 12 advisories:
  deliver() is check-then-act (busy scan + guard counts + insert not
  serialized — concurrent deliveries can both pass limits, two works on
  one target), bus row recorded before start_work_run with no rollback
  (phantom rows inflate pair/hour caps on a refused start), existence/
  disabled/brain denials before the peer check leak caterva-external bot
  state to the model (enum oracle), self-messaging passes is_peer (only
  the busy guard defuses it), thread id counter resets on restart (same
  second could reuse a thread id), bus_thread_depth store query unused
  (depth from RunOrigin), BusAck::delivered ignored, FK to bots without
  ON DELETE if a delete path exists, `_ => None` weakened the origin
  match.
- L6 (evidence): independent verifier (gentle-ai-verify mxtbuhvg-j-09m6)
  PASS 6/6: peer boundary (caterva membership; disabled/brainless/busy
  denied; no-caterva has no peers), guards (four measurements match stored
  data, Limits::default 3/40/10/30, denials name the limit, boundary
  tests pin just-under vs at-limit), loop safety (detached fire, depth+1
  through RunOrigin::Bot, root depth 1, pair/turn/hour caps bound
  ping-pong), storage (additive idempotent migration 0005, row only after
  guards pass, no row and no work on denials, hour window inclusive
  [hour_start, now] both pair directions), runtime tool (registered only
  from a binding, missing sink refuses, ask policy raises a Question
  first), suite 155 passed + 2 ignored, 0 warnings. One advisory:
  self-messaging passes is_peer and is defused only by the busy guard.
