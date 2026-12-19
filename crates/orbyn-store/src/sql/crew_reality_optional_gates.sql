-- Parallel Reality Testing unmeasured optional gates (migration 150).
-- Migration 130 stored offline_compatible/accessibility_passed as forced booleans.
-- These flags let an optional criterion the gate verifier did not measure stay NULL
-- (unmeasured) instead of being reported as a false failure. Existing rows were
-- measured booleans and default to measured = 1.

ALTER TABLE crew_reality_candidates
    ADD COLUMN offline_compatible_measured INTEGER NOT NULL DEFAULT 1
    CHECK(offline_compatible_measured IN (0,1));

ALTER TABLE crew_reality_candidates
    ADD COLUMN accessibility_passed_measured INTEGER NOT NULL DEFAULT 1
    CHECK(accessibility_passed_measured IN (0,1));
