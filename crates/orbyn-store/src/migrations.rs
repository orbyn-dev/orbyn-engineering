//! Ordered, forward-only schema; each entry applies once in `schema_migrations` and never changes.

use super::crew_schema::*;
use super::store_sql as sql;
pub const MIGRATIONS: &[(i64, &str)] = &[
    (1, INITIAL),
    (2, THREAD_LIFECYCLE),
    (3, COMPOSER),
    (4, TIMELINE),
    (5, CHECKPOINTS),
    (6, PULL_REQUESTS),
    (7, MODELS_AND_QUESTIONS),
    (8, PULL_WATCHES),
    (9, IN_PLACE_PROJECTS),
    (10, PROJECT_PREFERENCES),
    (11, AUTOMATIONS),
    (12, MODEL_OPTIONS),
    (13, STOP_REQUESTS),
    (14, MESSAGE_SEARCH),
    (15, RUN_FILE_CHANGES),
    (16, LIMIT_STOPS),
    (17, VISITS_AND_RESUMES),
    (18, PROJECT_SETUP),
    (19, PREPARATION_RETRY),
    (20, WORKTREE_CLEANUP),
    (21, PROJECT_ICONS),
    (22, PROJECT_IMAGE_HISTORY),
    (23, QUESTION_ATTACHMENTS),
    (24, PULL_GUIDES),
    (25, RUN_ENGINE_TURNS),
    (26, PROJECT_REMOVAL_KEEPS_THREADS),
    (27, TASK_RUNS),
    (28, TASK_RUN_LINKS),
    (29, ACCOUNT_SYNC),
    (30, CREW_TABLES),
    (31, CREW_ROUTES),
    (32, CREW_RUNS),
    (33, CREW_PROTECTED),
    (34, CREW_BUS),
    (35, ACCOUNT_OWNER),
    (36, CREW_BUS_EVENTS),
    (37, CREW_REVIEW),
    (38, CREW_AUTOPILOT),
    (39, CREW_MERGES),
    (40, ENGINE_INSTALLS),
    (41, CREW_BACKGROUND),
    (42, CREW_BACKGROUND_RUN_BUDGET),
    (43, CREW_GUARD_TARGETS),
    (44, CREW_AUTONOMY),
    (45, super::crew_merge_forge::SCHEMA),
    (46, sql!("crew_planning/crew_review_controls.sql")),
    (47, sql!("crew_background/crew_capacity.sql")),
    (48, sql!("crew_merges/crew_provenance.sql")),
    (49, sql!("crew_lessons/crew_backtest.sql")),
    (50, sql!("crew_background/crew_capacity_pause.sql")),
    (51, sql!("crew_merges/crew_escapes.sql")),
    (52, sql!("crew_merges/crew_escape_checks.sql")),
    (53, sql!("crew_lessons/crew_backtest_unresolved.sql")),
    (54, sql!("crew_background/crew_paused_starts.sql")),
    (55, sql!("crew_merges/crew_person_commits.sql")),
    (56, sql!("crew_merges/crew_merge_corrections.sql")),
    (57, sql!("crew_background/crew_background_daily.sql")),
    (58, sql!("crew_merges/crew_escape_retention.sql")),
    (59, sql!("crew_background/crew_background_events.sql")),
    (60, sql!("crew_planning/deliverables/crew_notes.sql")),
    (61, sql!("threads/plan_mode_reset.sql")),
    (62, sql!("integrations/issues.sql")),
    (63, sql!("core/code_runs.sql")),
    (64, sql!("threads/profiles.sql")),
    (65, sql!("integrations/project_repos.sql")),
    (66, sql!("threads/thread_repos.sql")),
    (67, sql!("core/library.sql")),
    (68, sql!("core/approval_via.sql")),
    (69, sql!("threads/thread_import.sql")),
    (70, sql!("integrations/pull_repos.sql")),
    (71, sql!("crew_lessons/crew_backtest_lane_kind.sql")),
    (72, sql!("core/library_env_key_presence.sql")),
    (73, sql!("core/attachment_sources.sql")),
    (74, sql!("core/code_run_waits.sql")),
    (75, sql!("core/billed_events.sql")),
    (76, sql!("crew_planning/crew_manual_checks.sql")),
    (77, sql!("crew_background/crew_watches.sql")),
    (78, sql!("crew_background/crew_needs_you.sql")),
    (79, sql!("crew_planning/crew_resume.sql")),
    (80, sql!("crew_lessons/crew_lessons.sql")),
    (81, sql!("crew_lessons/crew_lessons_left_out.sql")),
    (82, sql!("crew_background/crew_background_not_started.sql")),
    (83, sql!("crew_background/crew_needs_you_notified.sql")),
    (84, sql!("crew_lessons/crew_lessons_rev.sql")),
    (85, sql!("crew_lessons/crew_skill_proposals.sql")),
    (86, sql!("crew_planning/crew_task_stop_detail.sql")),
    (87, sql!("crew_background/crew_watch_change_reason.sql")),
    (88, sql!("crew_lessons/crew_eval_samples.sql")),
    (89, sql!("integrations/project_issue_trackers.sql")),
    (90, sql!("threads/thread_repos_base.sql")),
    (91, sql!("core/billed_reads.sql")),
    (92, sql!("integrations/pull_watch_repos.sql")),
    (93, sql!("core/checkpoint_repositories.sql")),
    (94, sql!("crew_background/crew_watch_change_run.sql")),
    (95, sql!("threads/drop_plan_mode.sql")),
    (96, sql!("core/agent_device_grants.sql")),
    (97, sql!("core/agent_device_grant_facts.sql")),
    (98, sql!("crew_background/crew_digest_claims.sql")),
    (99, sql!("core/agent_device_grant_pause.sql")),
    (100, sql!("crew_merges/crew_merge_revert_reason.sql")),
    (101, sql!("crew_merges/crew_head_proofs.sql")),
    (102, sql!("integrations/pull_guide_repos.sql")),
    (103, sql!("threads/runs_session_move.sql")),
    (
        104,
        sql!("crew_lessons/crew_lessons_seen_and_correction.sql"),
    ),
    (105, sql!("threads/runs_usage.sql")),
    (106, sql!("crew_planning/crew_run_signatures.sql")),
    (107, sql!("integrations/pull_viewed_repos.sql")),
    (108, sql!("crew_merges/crew_solo_merges.sql")),
    (109, sql!("crew_background/crew_area_promotion.sql")),
    (110, sql!("crew_planning/crew_finding_dismissals.sql")),
    (111, sql!("crew_planning/crew_task_checks.sql")),
    (112, sql!("crew_merges/crew_artifact_prunes.sql")),
    (113, sql!("core/memory.sql")),
    (114, sql!("crew_planning/crew_added_lanes.sql")),
    (115, sql!("crew_lessons/crew_oracle.sql")),
    (116, sql!("threads/usage_snapshots.sql")),
    (117, sql!("crew_background/crew_bot_queue.sql")),
    (118, sql!("integrations/issue_watches_and_suggestions.sql")),
    (119, sql!("crew_planning/crew_goals.sql")),
    (120, sql!("crew_planning/crew_futures.sql")),
    (121, sql!("threads/thread_parent_run.sql")),
    (122, sql!("crew_planning/crew_decisions.sql")),
    (123, sql!("threads/session_plan_revisions.sql")),
    (124, sql!("crew_planning/crew_plan_steps.sql")),
    (125, sql!("threads/session_plan_continuations.sql")),
    (126, sql!("threads/step_watches.sql")),
    (127, sql!("private_security_reviews.sql")),
    (128, sql!("crew_continuity.sql")),
    (129, sql!("crew_always_on_and_grants.sql")),
    (130, sql!("crew_reality.sql")),
    (131, sql!("crew_routines_and_maintenance.sql")),
    (132, sql!("crew_planning/crew_counterexamples.sql")),
    (133, sql!("crew_planning/crew_counterexamples_reality.sql")),
    // 128–131 Next-Gen; 132–133 Counterexamples; 134–140 reconciled stack; 141 plugins/voice/computer; 143 dispatch-intent index (renumbered; E2 holds 142).
    (134, sql!("threads/usage_requests.sql")),
    (135, sql!("crew_planning/direct/crew_direct_messages.sql")),
    (
        136,
        sql!("crew_planning/direct/crew_skill_partial_read.sql"),
    ),
    (
        137,
        sql!("crew_planning/deliverables/crew_deliverables.sql"),
    ),
    (
        138,
        sql!("crew_planning/checkpoints/crew_checkpoint_requests.sql"),
    ),
    (
        139,
        sql!("crew_planning/direct/crew_direct_messages_attachments.sql"),
    ),
    (140, sql!("crew_planning/crew_workflows.sql")),
    (141, sql!("core/plugins_and_computer_grants.sql")),
    // 142–153: stall asks (142), dispatch intents (143), store hardening/cascade/index (144–147), channel runs (148), claude cleanup (149), provenance (150), optional gates/repair proposals (151–152), decision dedup (153).
    (
        142,
        sql!("crew_planning/checkpoints/crew_checkpoint_requests_all_channel.sql"),
    ),
    (143, sql!("crew_background/crew_dispatch_intents.sql")),
    (144, sql!("store_hardening_indexes.sql")),
    (145, sql!("crew_dispatch_intents_cascade.sql")),
    (146, sql!("private_security_reviews_cascade.sql")),
    (147, sql!("usage_requests_cumulative_index.sql")),
    (148, sql!("crew_continuity/crew_channel_runs.sql")),
    (149, sql!("core/claude_engine_path_cleanup.sql")),
    (150, sql!("crew_planning/direct/provenance.sql")),
    (151, sql!("crew_reality_optional_gates.sql")),
    (152, sql!("crew_maintenance_repair_proposals.sql")),
    (153, sql!("crew_decisions/crew_decision_task_seen.sql")),
];
// Keep the latest twenty redacted install, update and removal results per engine.
const ENGINE_INSTALLS: &str = r#"
CREATE TABLE engine_installs (
    id TEXT PRIMARY KEY,
    engine TEXT NOT NULL,
    kind TEXT NOT NULL,
    started_at TEXT NOT NULL,
    finished_at TEXT NOT NULL,
    ok INTEGER NOT NULL,
    reason TEXT,
    command TEXT,
    exit_status INTEGER,
    from_version TEXT,
    to_version TEXT,
    output TEXT NOT NULL DEFAULT ''
);
CREATE INDEX engine_installs_by_engine ON engine_installs (engine, finished_at DESC);
"#;
// The account's settings sync, per zone: the cursor and the capture switch, the local copy
// of the zone's record with each field's stamp (and whether this device applied it: only a field
// that came from the account is ever applied, and once), the outbox of fields not yet uploaded (one row
// per changed field, with the time the person made the edit and the stamp it replaced, so a
// concurrent edit on another device can be told from an older one), the offline edits that lost,
// and the settings kept local because they are over a limit. Non-secret: no key, token or
// password is stored here, and nothing is written until the person's account is on.
const ACCOUNT_SYNC: &str = r#"
CREATE TABLE account_sync (
    zone TEXT PRIMARY KEY,
    capture INTEGER NOT NULL DEFAULT 0,
    device TEXT NOT NULL,
    hlc_wall INTEGER NOT NULL DEFAULT 0,
    hlc_counter INTEGER NOT NULL DEFAULT 0,
    version INTEGER
);
CREATE TABLE account_fields (
    zone TEXT NOT NULL,
    field TEXT NOT NULL,
    value TEXT NOT NULL,
    wall INTEGER NOT NULL,
    counter INTEGER NOT NULL,
    device TEXT NOT NULL,
    applied INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (zone, field)
);
CREATE TABLE account_outbox (
    zone TEXT NOT NULL,
    field TEXT NOT NULL,
    value TEXT NOT NULL,
    wall INTEGER NOT NULL,
    counter INTEGER NOT NULL,
    device TEXT NOT NULL,
    edited_at INTEGER NOT NULL,
    base_wall INTEGER,
    base_counter INTEGER,
    base_device TEXT,
    PRIMARY KEY (zone, field)
);
CREATE TABLE account_conflicts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    zone TEXT NOT NULL,
    field TEXT NOT NULL,
    kept TEXT NOT NULL,
    lost TEXT NOT NULL,
    at_ms INTEGER NOT NULL
);
CREATE TABLE account_skipped (
    zone TEXT NOT NULL,
    field TEXT NOT NULL,
    PRIMARY KEY (zone, field)
);
"#;
// One row per firing of a task, kept to the last 50. How the run ended is read from
// the run when listed, so nothing here goes stale. The link to the run is in 28.
const TASK_RUNS: &str = r#"
CREATE TABLE task_runs (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES scheduled_tasks(id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    started_at TEXT NOT NULL,
    started_unix INTEGER NOT NULL,
    thread_id TEXT,
    status TEXT NOT NULL,
    error TEXT
);
CREATE INDEX task_runs_by_task ON task_runs(task_id, started_unix);
"#;
// A firing queues a message, and the run made from it carries that message's id, so
// the history finds its own run even when many firings share one thread. A database
// that ran 27 before these columns existed picks them up here.
const TASK_RUN_LINKS: &str = r#"
ALTER TABLE task_runs ADD COLUMN queued_id TEXT;
ALTER TABLE runs ADD COLUMN queued_message_id TEXT;
CREATE INDEX runs_by_queued_message ON runs(queued_message_id);
"#;
// Removing a project keeps its threads archived: the project stays as a hidden tombstone
// so the restrictive thread FK holds, and each thread keeps its project name.
const PROJECT_REMOVAL_KEEPS_THREADS: &str = r#"
ALTER TABLE projects ADD COLUMN removed_at TEXT;
ALTER TABLE threads ADD COLUMN removed_project_name TEXT;
"#;
// The engine session and turn a run spoke in, so a rewind can ask the engine to
// drop that turn and everything after it from the same session. Nullable: a run
// written before this, or by an engine without turn ids, simply cannot.
const RUN_ENGINE_TURNS: &str = r#"
ALTER TABLE runs ADD COLUMN engine_session TEXT;
ALTER TABLE runs ADD COLUMN engine_turn TEXT;
"#;
// A review guide is this service's own, per project and pull request number, like
// viewed-file marks. It never reaches the forge. The writer thread may be deleted.
const PULL_GUIDES: &str = r#"
CREATE TABLE pull_guides (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    number INTEGER NOT NULL CHECK(number >= 1),
    head_sha TEXT,
    stops TEXT NOT NULL,
    thread_id TEXT REFERENCES threads(id) ON DELETE SET NULL,
    written_at TEXT NOT NULL,
    PRIMARY KEY (project_id, number)
) WITHOUT ROWID;
"#;
// A custom answer may carry files. They are kept beside the answer it belongs
// to and are never sent to an engine that has no attachment field for them.
const QUESTION_ATTACHMENTS: &str = "ALTER TABLE question_requests ADD COLUMN attachments TEXT;";

// Image selections are remembered atomically with metadata. This also fences
// writers that do not advance the revision when project trust changes.
const PROJECT_IMAGE_HISTORY: &str = r#"
CREATE TABLE project_image_history (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    selection_count INTEGER NOT NULL CHECK(selection_count >= 1),
    last_used INTEGER NOT NULL CHECK(last_used >= 0),
    PRIMARY KEY(project_id, path)
) WITHOUT ROWID;
"#;

// Older writers cannot honor icon metadata/revisions. Existing names and project
// authority remain unchanged; old schemas refuse this version before writing.
const PROJECT_ICONS: &str = r#"
ALTER TABLE projects ADD COLUMN project_icon TEXT;
ALTER TABLE projects ADD COLUMN favicon_path TEXT;
ALTER TABLE projects ADD COLUMN metadata_revision INTEGER NOT NULL DEFAULT 0
    CHECK(typeof(metadata_revision) = 'integer' AND metadata_revision >= 0);
"#;

// Semantic writer fence: older cleanup writers ignore project Off/Custom and
// could remove a protected worktree. Preserve all existing values; schema 19
// rejects this version before opening its writer. No backfill or table rewrite.
const WORKTREE_CLEANUP: &str = "SELECT 1;";

// Captured project code and input belong to preparation, never to a retry request.
// Null captures from schema 18 remain unavailable rather than guessing a command.
const PREPARATION_RETRY: &str = r#"
ALTER TABLE thread_setup ADD COLUMN script TEXT;
ALTER TABLE thread_setup ADD COLUMN run_id TEXT;
ALTER TABLE thread_setup ADD COLUMN prompt TEXT;
ALTER TABLE thread_setup ADD COLUMN attachment_ids TEXT;
ALTER TABLE thread_setup ADD COLUMN engine TEXT;
ALTER TABLE thread_setup ADD COLUMN model_selection TEXT;
ALTER TABLE runs ADD COLUMN preparation_retry_of TEXT;
ALTER TABLE runs ADD COLUMN preparation_handoff TEXT;
ALTER TABLE queued_messages ADD COLUMN preparation_run_id TEXT;
"#;

// Thread creation and its first-turn setup fence commit together. Older cores
// reject this schema before opening a writer, rather than ignoring that fence.
const PROJECT_SETUP: &str = r#"
CREATE TABLE thread_setup (
    thread_id TEXT PRIMARY KEY REFERENCES threads(id) ON DELETE CASCADE,
    owner_epoch TEXT NOT NULL,
    name TEXT NOT NULL CHECK(length(name) > 0),
    wait_for_exit INTEGER NOT NULL CHECK(wait_for_exit IN (0, 1)),
    status TEXT NOT NULL CHECK(status IN ('preparing', 'running', 'finished', 'failed')),
    terminal_id TEXT,
    exit_code INTEGER,
    CHECK((status = 'preparing' AND terminal_id IS NULL AND exit_code IS NULL)
       OR (status = 'running' AND terminal_id IS NOT NULL AND exit_code IS NULL)
       OR (status = 'finished' AND terminal_id IS NOT NULL AND exit_code IS NOT NULL)
       OR (status = 'failed' AND exit_code IS NULL))
);
"#;

// `resume_tries` counts automatic continuations since your last message.
const VISITS_AND_RESUMES: &str = r#"
ALTER TABLE threads ADD COLUMN visited_at TEXT;
ALTER TABLE threads ADD COLUMN resume_tries INTEGER NOT NULL DEFAULT 0;
"#;

// A limit stop lives on the thread, since it outlasts the run that hit it. `resume_at`
// is a scheduled continuation; any new run, settle or archive clears the lot.
const LIMIT_STOPS: &str = r#"
ALTER TABLE threads ADD COLUMN woke_at TEXT;
ALTER TABLE threads ADD COLUMN limit_message TEXT;
ALTER TABLE threads ADD COLUMN limit_stopped_at TEXT;
ALTER TABLE threads ADD COLUMN limit_resets_at TEXT;
ALTER TABLE threads ADD COLUMN limit_resume_at TEXT;
"#;

// What a run changed, as bytes, for reading and restoring later whatever the folder
// holds by then. A state is `absent`, `stored`, or `unknown` when it was not captured.
const RUN_FILE_CHANGES: &str = r#"
CREATE TABLE run_file_changes (
    run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    before_state TEXT NOT NULL,
    before_bytes BLOB,
    after_state TEXT NOT NULL,
    after_bytes BLOB,
    recorded_at TEXT NOT NULL,
    PRIMARY KEY (run_id, path)
) WITHOUT ROWID;
"#;

// Whole messages for search, since a message is split over many events. Written with
// each event; this fills it from the log for threads that already exist. An engine can
// reuse a message id on a later turn, so a message belongs to its run. A fork's copied
// events have no run, which `run_key` writes as an empty string.
const MESSAGE_SEARCH: &str = r#"
CREATE TABLE thread_messages (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    run_key TEXT NOT NULL,
    message_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    role TEXT NOT NULL,
    ts TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (thread_id, run_key, message_id)
) WITHOUT ROWID;
CREATE INDEX thread_messages_by_time ON thread_messages(ts);

INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text)
SELECT body.thread_id, body.run_key, body.message_id, MIN(body.seq),
       COALESCE(head.role, 'assistant'), MIN(body.ts),
       group_concat(body.delta, '' ORDER BY body.seq)
FROM (
    SELECT thread_id, seq, ts, COALESCE(run_id, '') AS run_key,
           json_extract(event, '$.messageId') AS message_id,
           json_extract(event, '$.delta') AS delta
    FROM thread_events
    WHERE json_extract(event, '$.type') = 'TEXT_MESSAGE_CONTENT'
) AS body
LEFT JOIN (
    SELECT thread_id, COALESCE(run_id, '') AS run_key,
           json_extract(event, '$.messageId') AS message_id,
           MIN(json_extract(event, '$.role')) AS role
    FROM thread_events
    WHERE json_extract(event, '$.type') = 'TEXT_MESSAGE_START'
    GROUP BY thread_id, run_key, message_id
) AS head ON head.thread_id = body.thread_id AND head.run_key = body.run_key
    AND head.message_id = body.message_id
WHERE body.message_id IS NOT NULL
GROUP BY body.thread_id, body.run_key, body.message_id;
"#;

const STOP_REQUESTS: &str = r#"
ALTER TABLE runs ADD COLUMN stop_requested INTEGER NOT NULL DEFAULT 0;
"#;
const MODEL_OPTIONS: &str = r#"
ALTER TABLE threads ADD COLUMN options TEXT NOT NULL DEFAULT '{}';
ALTER TABLE queued_messages ADD COLUMN model TEXT;
ALTER TABLE queued_messages ADD COLUMN effort TEXT;
ALTER TABLE queued_messages ADD COLUMN options TEXT NOT NULL DEFAULT '{}';
"#;

const AUTOMATIONS: &str = r#"
CREATE TABLE scheduled_tasks (
    id TEXT PRIMARY KEY,
    task TEXT NOT NULL,
    next_run_at INTEGER,
    token_sha256 TEXT,
    secret TEXT
);
CREATE INDEX scheduled_tasks_due ON scheduled_tasks(next_run_at);

CREATE TABLE webhook_deliveries (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES scheduled_tasks(id) ON DELETE CASCADE,
    delivery TEXT NOT NULL,
    dedupe_key TEXT,
    received_unix INTEGER NOT NULL
);
CREATE INDEX deliveries_by_task ON webhook_deliveries(task_id, received_unix);
"#;

const PROJECT_PREFERENCES: &str = r#"
CREATE TABLE project_preferences (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (project_id, key)
) WITHOUT ROWID;
"#;

// Until now every project was cloned or created by Orbyn, so all are managed.
const IN_PLACE_PROJECTS: &str = r#"
ALTER TABLE projects ADD COLUMN managed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE projects ADD COLUMN scratch INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN scratch INTEGER NOT NULL DEFAULT 0;
UPDATE projects SET managed = 1;
"#;

const PULL_WATCHES: &str = r#"
CREATE TABLE pull_watches (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    number INTEGER NOT NULL,
    snapshot TEXT,
    comment_wakes INTEGER NOT NULL DEFAULT 0,
    failures INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    PRIMARY KEY (thread_id, number)
) WITHOUT ROWID;

CREATE TABLE pull_files_viewed (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    number INTEGER NOT NULL,
    path TEXT NOT NULL,
    PRIMARY KEY (project_id, number, path)
) WITHOUT ROWID;
"#;

const MODELS_AND_QUESTIONS: &str = r#"
ALTER TABLE threads ADD COLUMN effort TEXT;
ALTER TABLE threads ADD COLUMN goal TEXT;

CREATE TABLE question_requests (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    questions TEXT NOT NULL,
    state TEXT NOT NULL,
    answers TEXT,
    decided_by TEXT,
    decided_at TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX questions_by_run ON question_requests(run_id, state);
CREATE INDEX questions_by_thread ON question_requests(thread_id, state);
"#;

const THREAD_LIFECYCLE: &str = r#"
ALTER TABLE threads ADD COLUMN parent_thread_id TEXT REFERENCES threads(id) ON DELETE CASCADE;
ALTER TABLE threads ADD COLUMN relation TEXT;
ALTER TABLE threads ADD COLUMN pinned_at TEXT;
ALTER TABLE threads ADD COLUMN archived_at TEXT;
ALTER TABLE threads ADD COLUMN settled_at TEXT;
ALTER TABLE threads ADD COLUMN snoozed_until TEXT;
ALTER TABLE threads ADD COLUMN unread INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN auto_settle INTEGER;
-- Un-settling holds off automatic settling until new activity.
ALTER TABLE threads ADD COLUMN settle_hold INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN position REAL NOT NULL DEFAULT 0;
CREATE INDEX threads_by_parent ON threads(parent_thread_id);
"#;

const COMPOSER: &str = r#"
ALTER TABLE threads ADD COLUMN permission_mode TEXT NOT NULL DEFAULT 'supervised';
ALTER TABLE threads ADD COLUMN plan_mode INTEGER NOT NULL DEFAULT 0;
CREATE TABLE queued_messages (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    prompt TEXT NOT NULL,
    attachment_ids TEXT NOT NULL,
    held INTEGER NOT NULL DEFAULT 0,
    -- Sent next, ahead of the order, and not held by the stop it caused.
    urgent INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX queued_by_thread ON queued_messages(thread_id, urgent);
CREATE TABLE attachments (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL,
    path TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX attachments_by_thread ON attachments(thread_id);
"#;

const TIMELINE: &str = r#"
CREATE TABLE thread_items (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    item_id TEXT NOT NULL,
    run_id TEXT,
    kind TEXT NOT NULL,
    raw TEXT NOT NULL,
    exit_code INTEGER,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (thread_id, item_id)
) WITHOUT ROWID;
ALTER TABLE threads ADD COLUMN usage TEXT;
"#;

const CHECKPOINTS: &str = r#"
CREATE TABLE checkpoints (
    run_id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    start_sha TEXT NOT NULL,
    end_sha TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX checkpoints_by_thread ON checkpoints(thread_id, created_at);
-- Conversation carried into the next run when no engine session can continue it.
ALTER TABLE threads ADD COLUMN handoff TEXT;
"#;

const PULL_REQUESTS: &str = r#"
CREATE TABLE thread_pull_requests (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    number INTEGER NOT NULL,
    url TEXT NOT NULL,
    title TEXT NOT NULL,
    state TEXT NOT NULL,
    head TEXT NOT NULL,
    base TEXT NOT NULL,
    author TEXT,
    PRIMARY KEY (thread_id, number)
);
"#;

const INITIAL: &str = r#"
CREATE TABLE projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    trusted INTEGER NOT NULL DEFAULT 0,
    is_git INTEGER NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE threads (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id),
    title TEXT NOT NULL,
    engine TEXT NOT NULL,
    model TEXT,
    cwd TEXT NOT NULL,
    worktree_path TEXT,
    worktree_branch TEXT,
    worktree_base TEXT,
    skill_profile TEXT,
    engine_session TEXT,
    next_seq INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX threads_by_project ON threads(project_id, updated_at);

CREATE TABLE runs (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    engine TEXT NOT NULL,
    state TEXT NOT NULL,
    owner_epoch TEXT NOT NULL,
    error TEXT,
    started_at TEXT NOT NULL,
    ended_at TEXT
);
-- One active run per thread, enforced by the database.
CREATE UNIQUE INDEX runs_one_active ON runs(thread_id)
    WHERE state IN ('admitted', 'starting', 'running', 'awaiting_approval');
CREATE INDEX runs_by_thread ON runs(thread_id, started_at);
-- Terminal states never change, whichever code path tries.
CREATE TRIGGER runs_terminal_is_final BEFORE UPDATE ON runs
    WHEN OLD.state IN ('completed', 'failed', 'cancelled', 'interrupted')
BEGIN
    SELECT RAISE(ABORT, 'terminal run is final');
END;

CREATE TABLE thread_events (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    run_id TEXT,
    ts TEXT NOT NULL,
    event TEXT NOT NULL,
    PRIMARY KEY (thread_id, seq)
) WITHOUT ROWID;

CREATE TABLE approvals (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    engine TEXT NOT NULL,
    kind TEXT NOT NULL,
    target TEXT NOT NULL,
    summary TEXT NOT NULL,
    detail TEXT NOT NULL,
    state TEXT NOT NULL,
    decided_by TEXT,
    decided_at TEXT,
    created_at TEXT NOT NULL,
    event_seq INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX approvals_by_state ON approvals(state, created_at);
CREATE INDEX approvals_by_run ON approvals(run_id, state);

CREATE TABLE policy_rules (
    id TEXT PRIMARY KEY,
    effect TEXT NOT NULL,
    kind TEXT NOT NULL,
    pattern TEXT NOT NULL,
    engine TEXT,
    note TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE audit_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts TEXT NOT NULL,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    target TEXT NOT NULL,
    decision TEXT,
    source TEXT NOT NULL,
    thread_id TEXT,
    run_id TEXT,
    detail TEXT NOT NULL
);
CREATE INDEX audit_by_thread ON audit_events(thread_id, id);
CREATE TRIGGER audit_events_no_update BEFORE UPDATE ON audit_events
BEGIN
    SELECT RAISE(ABORT, 'audit log is append-only');
END;
CREATE TRIGGER audit_events_no_delete BEFORE DELETE ON audit_events
BEGIN
    SELECT RAISE(ABORT, 'audit log is append-only');
END;

CREATE TABLE skill_profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    skills TEXT NOT NULL
);

CREATE TABLE custom_engines (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    tier TEXT NOT NULL,
    target TEXT NOT NULL,
    args TEXT NOT NULL
);

CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

// Which account the zone's local record belongs to, so a different account signing in on the same
// data folder starts from nothing instead of inheriting the first one's changes.
const ACCOUNT_OWNER: &str = "ALTER TABLE account_sync ADD COLUMN account TEXT;";
