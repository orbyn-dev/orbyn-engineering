-- H27: the facts a request compares before a stored grant may answer. A grant made
-- for a removed device must not cover a new device that reuses its id, so the live
-- platform and name are kept beside the grant and checked every time. Older rows
-- have no facts and therefore match no live device: they ask again.
ALTER TABLE agent_device_grants ADD COLUMN platform TEXT;
ALTER TABLE agent_device_grants ADD COLUMN name TEXT;
ALTER TABLE agent_device_grants ADD COLUMN granted_by TEXT;
ALTER TABLE agent_device_grants ADD COLUMN mode TEXT;
