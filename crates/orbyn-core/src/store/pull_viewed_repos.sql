-- Migration 107: viewed-file marks belong to one repository of the project (docs/multi-repo.md, "Pull requests").
-- Two repositories can both have a #12. Every existing mark moves to the project's own repository, which is
-- the project's id, so a project with one repository is unchanged.
CREATE TABLE pull_files_viewed_by_repo (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    repo_id TEXT NOT NULL,
    number INTEGER NOT NULL,
    path TEXT NOT NULL,
    PRIMARY KEY (project_id, repo_id, number, path)
) WITHOUT ROWID;
INSERT INTO pull_files_viewed_by_repo (project_id, repo_id, number, path)
    SELECT project_id, project_id, number, path FROM pull_files_viewed;
DROP TABLE pull_files_viewed;
ALTER TABLE pull_files_viewed_by_repo RENAME TO pull_files_viewed;
