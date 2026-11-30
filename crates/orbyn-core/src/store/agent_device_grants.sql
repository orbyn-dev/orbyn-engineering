-- H27: a thread-scoped grant for one agent to drive one device. The primary key is
-- thread + device, so a grant never covers another device, and one thread can hold
-- at most one row per device. Grants are dropped with the thread.
CREATE TABLE agent_device_grants (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    agent TEXT NOT NULL,
    granted_at TEXT NOT NULL,
    PRIMARY KEY (thread_id, device_id)
);
