-- Presence of this row prevents bypassing reconciliation via the stage 1 API.
CREATE TABLE recovery_runtime (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    expires_utc INTEGER NOT NULL,
    owner TEXT NOT NULL DEFAULT (hex(randomblob(16)))
);
