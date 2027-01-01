-- Reserve the Git ref number before creating anything outside SQLite. Gaps
-- survive a crash so a later capture never reuses a partially written ref.
CREATE TABLE checkpoint_slots (
    seq INTEGER PRIMARY KEY,
    owner TEXT NOT NULL,
    intent TEXT UNIQUE,
    published INTEGER NOT NULL DEFAULT 0 CHECK(published IN (0,1))
);
CREATE INDEX checkpoint_owner ON checkpoint_slots(owner,seq);

CREATE TABLE checkpoints (
    seq INTEGER PRIMARY KEY REFERENCES checkpoint_slots(seq),
    payload TEXT NOT NULL,
    checksum TEXT NOT NULL
);

CREATE TABLE checkpoint_heads (
    owner TEXT PRIMARY KEY NOT NULL,
    seq INTEGER NOT NULL REFERENCES checkpoints(seq)
);
