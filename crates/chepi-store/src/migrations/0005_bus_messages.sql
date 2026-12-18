-- 0005: the caterva bus (§5, §7): bot-to-bot messages with sender, target,
-- text, thread, depth and time, so the guards can count the chain depth of
-- a thread, its turns, the pair rate and the sender's hourly cap.

CREATE TABLE bus_messages (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    from_bot TEXT NOT NULL REFERENCES bots(id),
    to_bot   TEXT NOT NULL REFERENCES bots(id),
    text     TEXT NOT NULL,
    thread   TEXT NOT NULL,
    -- Depth of the message in its bot→bot chain: the depth the message it
    -- replies to had + 1; a message with no parent starts at depth 1.
    depth    INTEGER NOT NULL,
    at       INTEGER NOT NULL
);

CREATE INDEX idx_bus_thread ON bus_messages(thread, id);
CREATE INDEX idx_bus_pair ON bus_messages(from_bot, to_bot, at);
CREATE INDEX idx_bus_sender_hour ON bus_messages(from_bot, at);
