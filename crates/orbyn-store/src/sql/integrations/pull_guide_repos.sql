-- Migration 102: a review guide belongs to one repository of the project (docs/multi-repo.md, "Pull requests").
-- Two repositories can both have a #12. Every existing guide moves to the project's own repository, which is
-- the project's id, so a project with one repository is unchanged.
CREATE TABLE pull_guides_by_repo (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    repo_id TEXT NOT NULL,
    number INTEGER NOT NULL CHECK(number >= 1),
    head_sha TEXT,
    stops TEXT NOT NULL,
    thread_id TEXT REFERENCES threads(id) ON DELETE SET NULL,
    written_at TEXT NOT NULL,
    PRIMARY KEY (project_id, repo_id, number)
) WITHOUT ROWID;
INSERT INTO pull_guides_by_repo (project_id, repo_id, number, head_sha, stops, thread_id, written_at)
    SELECT project_id, project_id, number, head_sha, stops, thread_id, written_at FROM pull_guides;
DROP TABLE pull_guides;
ALTER TABLE pull_guides_by_repo RENAME TO pull_guides;
