-- Migration 104: Crew lessons seen count, window days, and person correction subtype (issue #2903).
-- `seen_count` records how many tasks carried the same failure fingerprint within `window_days`
-- ("Seen on N tasks in 60 days"); `window_days` records that window length (60); both are null for
-- pre-migration rows or other sources.
-- `correction_subtype` records the person action subtype for `person` lessons (`answer`, `override`,
-- `finding_edit`); null for hand-added lessons, other sources, or pre-migration rows.
ALTER TABLE crew_lessons ADD COLUMN seen_count INTEGER CHECK(seen_count IS NULL OR seen_count >= 1);
ALTER TABLE crew_lessons ADD COLUMN window_days INTEGER CHECK(window_days IS NULL OR window_days >= 1);
ALTER TABLE crew_lessons ADD COLUMN correction_subtype TEXT CHECK(correction_subtype IS NULL OR correction_subtype IN ('answer', 'override', 'finding_edit'));
