-- Migration 99: a person taking over a device an agent holds a grant for (frame device-agent-paused). The grant stays,
-- the agent's next request is refused with a fixed sentence until the person hands the device back, and a new answer to a
-- request resets it. The flag survives a restart, so a restart never gives the device back by itself.
ALTER TABLE agent_device_grants ADD COLUMN paused INTEGER NOT NULL DEFAULT 0;
