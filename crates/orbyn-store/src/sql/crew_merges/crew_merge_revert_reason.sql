-- Migration 100: why a person reverted a merge (the optional reason on a Review queue revert). Nullable and never backfilled: a
-- merge reverted before this, or by the watch, has none. The text is scrubbed before it is stored and never read by a check.
ALTER TABLE crew_merges ADD COLUMN reverted_reason TEXT;
