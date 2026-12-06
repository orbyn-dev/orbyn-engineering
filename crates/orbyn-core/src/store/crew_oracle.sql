-- Migration 115: opt-in per-project independent oracle settings and read-only oracle run records.
-- Default is Off (`enabled = 0`) and gating Off (`gate_enabled = 0`). No secrets, prompts, or file text are stored.
CREATE TABLE crew_oracle_settings (
    project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0, 1)),
    runner_kind TEXT NOT NULL DEFAULT 'mutation_runner' CHECK(runner_kind IN ('second_engine', 'mutation_runner')),
    engine_id TEXT,
    tool_command TEXT,
    gate_enabled INTEGER NOT NULL DEFAULT 0 CHECK(gate_enabled IN (0, 1)),
    rounds INTEGER NOT NULL DEFAULT 2 CHECK(rounds >= 0 AND rounds <= 5),
    updated_unix INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE crew_oracle_runs (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL REFERENCES crew_tasks(id) ON DELETE CASCADE,
    commit_sha TEXT NOT NULL,
    runner_kind TEXT NOT NULL CHECK(runner_kind IN ('second_engine', 'mutation_runner')),
    status TEXT NOT NULL CHECK(status IN ('passed', 'failed', 'not_installed', 'not_measured', 'stopped', 'running', 'skipped')),
    tool_name TEXT,
    tool_version TEXT,
    author_engine TEXT,
    author_family TEXT,
    author_model TEXT,
    builder_engine TEXT,
    builder_family TEXT,
    builder_model TEXT,
    independence TEXT CHECK(independence IS NULL OR independence IN ('another_vendor', 'same_vendor', 'same_engine', 'no_second_engine')),
    made INTEGER NOT NULL DEFAULT 0 CHECK(made >= 0),
    killed INTEGER NOT NULL DEFAULT 0 CHECK(killed >= 0),
    survived INTEGER NOT NULL DEFAULT 0 CHECK(survived >= 0),
    round INTEGER NOT NULL DEFAULT 1 CHECK(round >= 0),
    max_rounds INTEGER NOT NULL DEFAULT 2 CHECK(max_rounds >= 0),
    summary TEXT NOT NULL DEFAULT '',
    setup_hint TEXT,
    survivors TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(survivors)),
    checks TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(checks)),
    created_unix INTEGER NOT NULL,
    finished_unix INTEGER
);

CREATE INDEX crew_oracle_runs_by_task ON crew_oracle_runs(task_id, created_unix DESC);
CREATE INDEX crew_oracle_runs_by_project ON crew_oracle_runs(project_id, created_unix DESC);
