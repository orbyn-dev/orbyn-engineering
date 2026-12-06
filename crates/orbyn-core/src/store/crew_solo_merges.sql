-- Migration 108: recorded local non-crew merges for the Trust crew-vs-solo baseline (issue #2744).
-- Never invented or extrapolated from author emails: a row is written only when a non-crew merge is observed
-- locally or through a non-crew Orbyn merge path.
CREATE TABLE crew_solo_merges (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    commit_id TEXT NOT NULL CHECK(length(commit_id) IN (40, 64) AND commit_id NOT GLOB '*[^0-9a-f]*'),
    thread_id TEXT,
    engine TEXT,
    areas TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(areas)),
    reverted INTEGER NOT NULL DEFAULT 0 CHECK(reverted IN (0, 1)),
    reworked INTEGER NOT NULL DEFAULT 0 CHECK(reworked IN (0, 1)),
    duration_secs INTEGER CHECK(duration_secs IS NULL OR duration_secs >= 0),
    tokens INTEGER CHECK(tokens IS NULL OR tokens >= 0),
    source TEXT NOT NULL CHECK(source IN ('thread_pull', 'project_pull', 'local_git', 'recorded')),
    merged_unix INTEGER NOT NULL,
    PRIMARY KEY (project_id, commit_id)
);
CREATE INDEX crew_solo_merges_by_project ON crew_solo_merges(project_id, merged_unix);
