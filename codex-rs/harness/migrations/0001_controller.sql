CREATE TABLE milestone (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    initial TEXT NOT NULL,
    snapshot TEXT NOT NULL
);

CREATE TABLE task_events (
    seq INTEGER PRIMARY KEY,
    event_id TEXT NOT NULL UNIQUE,
    utc_seconds INTEGER NOT NULL,
    request TEXT NOT NULL,
    assignment TEXT NOT NULL,
    notices TEXT NOT NULL
);

CREATE TABLE outbox (
    seq INTEGER PRIMARY KEY REFERENCES task_events(seq),
    significant INTEGER NOT NULL,
    acknowledged INTEGER NOT NULL DEFAULT 0
);

CREATE TRIGGER immutable_update BEFORE UPDATE ON task_events
BEGIN SELECT RAISE(ABORT, 'immutable journal'); END;
CREATE TRIGGER immutable_delete BEFORE DELETE ON task_events
BEGIN SELECT RAISE(ABORT, 'immutable journal'); END;
