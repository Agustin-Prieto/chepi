-- 0001: the initial schema — the eleven tables of design §7.

-- A bot: persona + brain + runtime + computer + tools. `enabled` is
-- stored; `running` is never stored — it is derived from running works
-- (§3, §7) through the works table.
CREATE TABLE bots (
    id               TEXT PRIMARY KEY,
    name             TEXT NOT NULL,
    color            TEXT NOT NULL,
    instructions     TEXT NOT NULL,
    enabled          INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    brain_connection TEXT,
    brain_model      TEXT,
    -- BrainParams as JSON; the domain has no normalized shape for it.
    brain_params     TEXT,
    -- JSON: "chepi" | {"delegated": "<connection id>"}.
    runtime          TEXT NOT NULL,
    -- JSON: {"local": {"path": …}} | {"container": {"image": …}} |
    -- {"devbox": {"host": …}}; NULL when the bot only converses.
    computer         TEXT,
    -- JSON: [{"tool": "exec", "policy": "auto|ask|deny"}, …].
    tools            TEXT NOT NULL,
    created_at       INTEGER NOT NULL
);

CREATE TABLE catervas (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    -- JSON array of bot ids; also the default peer graph (§3).
    bot_ids    TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

-- A connection a bot may use. NEVER carries key material (§8): keys live
-- in the OS keychain (or a 0600 file) under `account`, and are read at
-- call time through the KeySource port.
CREATE TABLE connections (
    id         TEXT PRIMARY KEY,
    kind       TEXT NOT NULL CHECK (kind IN ('openrouter', 'openai_compatible', 'anthropic', 'unmapped')),
    base_url   TEXT,
    unmapped   TEXT,
    label      TEXT NOT NULL,
    account    TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE chats (
    id         TEXT PRIMARY KEY,
    bot        TEXT NOT NULL REFERENCES bots(id),
    turns      INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

-- A work: a job with its own session. `transcript` is the relative
-- pointer to its JSONL file under the state dir (§7); `transcript_lines`
-- is the index field the timeline and the UI read without opening files.
CREATE TABLE works (
    id               TEXT PRIMARY KEY,
    bot              TEXT NOT NULL REFERENCES bots(id),
    status           TEXT NOT NULL CHECK (status IN ('running', 'done', 'failed')),
    transcript       TEXT,
    transcript_lines INTEGER NOT NULL DEFAULT 0,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL
);

-- Timeline rows (§7): origin, the work transcript pointer, and the usage
-- of the run that produced them.
CREATE TABLE messages (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    bot               TEXT NOT NULL REFERENCES bots(id),
    chat              TEXT REFERENCES chats(id),
    origin            TEXT NOT NULL CHECK (origin IN ('chat', 'routine', 'work')),
    work              TEXT REFERENCES works(id),
    role              TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    text              TEXT NOT NULL,
    usage_input       INTEGER NOT NULL,
    usage_output      INTEGER NOT NULL,
    usage_cost_micros INTEGER NOT NULL,
    at                INTEGER NOT NULL
);

-- One row per agent run: the usage ledger at run granularity (§7, §8).
CREATE TABLE runs (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    bot               TEXT NOT NULL REFERENCES bots(id),
    work              TEXT REFERENCES works(id),
    usage_input       INTEGER NOT NULL,
    usage_output      INTEGER NOT NULL,
    usage_cost_micros INTEGER NOT NULL,
    started_at        INTEGER NOT NULL,
    finished_at       INTEGER
);

CREATE TABLE routines (
    id         TEXT PRIMARY KEY,
    bot        TEXT NOT NULL REFERENCES bots(id),
    label      TEXT NOT NULL,
    -- The routine's own toggle, independent of the bot's `enabled` (§3).
    enabled    INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    every_secs INTEGER NOT NULL,
    last_run   INTEGER
);

-- A permission ask (§6): the loop pauses until the human decides.
-- `decision` NULL means open; the daemon resumes paused loops from these
-- rows after a restart.
CREATE TABLE questions (
    id          TEXT PRIMARY KEY,
    bot         TEXT NOT NULL REFERENCES bots(id),
    work        TEXT REFERENCES works(id),
    tool        TEXT NOT NULL,
    prompt      TEXT NOT NULL,
    decision    TEXT CHECK (decision IN ('allow_once', 'allow_always', 'deny')),
    created_at  INTEGER NOT NULL,
    answered_at INTEGER
);

-- Usage entries at call granularity; plain rows, no core type yet.
CREATE TABLE usage (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    bot           TEXT NOT NULL REFERENCES bots(id),
    work          TEXT REFERENCES works(id),
    input_tokens  INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cost_micros   INTEGER NOT NULL,
    at            INTEGER NOT NULL
);

-- Every auto-approved tool execution lands here (§6, §8).
CREATE TABLE audit_log (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    at       INTEGER NOT NULL,
    bot      TEXT NOT NULL REFERENCES bots(id),
    what     TEXT NOT NULL,
    computer TEXT,
    outcome  TEXT NOT NULL CHECK (outcome IN ('ok', 'error'))
);

CREATE INDEX idx_messages_bot ON messages(bot, id);
CREATE INDEX idx_works_status ON works(status);
CREATE INDEX idx_works_bot ON works(bot);
CREATE INDEX idx_runs_bot ON runs(bot, started_at);
CREATE INDEX idx_routines_bot ON routines(bot);
CREATE INDEX idx_questions_open ON questions(bot, decision);
CREATE INDEX idx_usage_at ON usage(at);
CREATE INDEX idx_usage_bot ON usage(bot, at);
CREATE INDEX idx_audit_at ON audit_log(at);
