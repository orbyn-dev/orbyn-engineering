-- Migration 116: cached peer usage snapshots for multi-PC usage aggregation.
CREATE TABLE peer_usage_snapshots (
    device_id TEXT PRIMARY KEY,
    device_name TEXT NOT NULL,
    os TEXT NOT NULL,
    scanned_at TEXT NOT NULL,
    payload TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
