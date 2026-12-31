//! Crew guard rows, second group: escapes, lessons, skill proposals, profiles, settings and
//! selection, futures, threads, decisions, deliverables, always-on, reality, workspaces,
//! continuity, routines, maintenance and stop-all.

pub(super) static ROWS: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/crew/escapes/mark",
        "core crew_escape_mark: a person's mark of a merge of the named project as an escape, confirmed at once (the mark is the confirm); an existing possible escape is confirmed, a confirmed one returned unchanged, a dismissed one refused; the escape, its events and the audit row (first) in one transaction; bounded at 5,000 escapes; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/confirm",
        "core crew_escape_confirm: the only way an escape becomes confirmed; possible to confirmed only, the escape as seen (else stale), the same act twice writes nothing, the audit row first in the same transaction as the state and its event; confirmed escapes feed no breaker or router; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/dismiss",
        "core crew_escape_dismiss: possible to dismissed only, the escape as seen (else stale), the same act twice writes nothing, the audit row first in the same transaction as the state and its event; a dismissed escape is not offered again; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/gap",
        "core crew_escape_set_gap: a test gap or a tooling gap on a possible or confirmed escape, the escape as seen (else stale), the same gap twice writes nothing, a reclassified event and the audit row in one transaction; changes no count and starts nothing; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check",
        "core crew_escape_check_propose: a proposal of one new test file for a confirmed escape with a test gap (never a tooling gap), the escape and check as seen (else stale), the audit row first in the same transaction as the row and its check_proposed event; it writes no task and starts no worker; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check/accept",
        "core crew_escape_check_accept: the only route that starts a worker; the audit row and writing first, then the crew task through the router like crew_start; the worker may add test files only (its diff is judged against the test globs) and the proof must fail on the escaped merge and pass on the fix before the merge queue sees it; no lane is removed; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check/retry",
        "core crew_escape_check_retry: a failed check goes back to proposed, the audit row first in the same transaction; it starts nothing, only accept starts a worker; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check/withdraw",
        "core crew_escape_check_withdraw: withdraws a check that is not merged, the audit row first, then a worker still writing it is cancelled and a queued merge of it is turned down; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check/approve",
        "core crew_escape_check_approve: a person approves exactly the commit and the hash over the paths and bytes the core read from the worker's change, audit row first; only then does a proof that cannot be restricted run it; a different change needs a new approval; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/lessons",
        "core crew_lesson_add: Preview; a person's own words as a repository or global lesson, source person, the same secret scan and path rule as every lesson, audited in the same transaction; no agent tool reaches it; local only",
    ),
    (
        "PATCH",
        "/api/crew/lessons/{id}",
        "core crew_lesson_edit: Preview; a person's words with edited_by_person and names_path set, the lesson as seen (else stale), audited in the same transaction; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/disable",
        "core crew_lesson_set_enabled: Preview; the person's switch off, the lesson as seen (else stale), audited in the same transaction; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/enable",
        "core crew_lesson_set_enabled: Preview; the person's switch back on, the lesson as seen (else stale), audited in the same transaction; no agent tool reaches it; local only",
    ),
    (
        "DELETE",
        "/api/crew/lessons/{id}",
        "core crew_lesson_delete: Preview; the person's 10 s Undo, the lesson as seen (else stale), audited in the same transaction; hidden until undo and purged after; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/undo",
        "core crew_lesson_undo: Preview; restores a lesson while its 10 s Undo is open and bumps its rev, audited in the same transaction; after the window it is not found; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/promote",
        "core crew_lesson_promote: Preview; a repository lesson to global, never one that names a path, the lesson as seen (else stale), audited in the same transaction; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/demote",
        "core crew_lesson_demote: Preview; a global lesson back to one repository, the lesson as seen (else stale), audited in the same transaction; no agent tool reaches it; local only",
    ),
    (
        "PUT",
        "/api/crew/lessons/settings",
        "core crew_lessons_set_use: Preview; the person's per-repository use-lessons switch, audited in the same transaction; starts nothing and changes no lesson; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/skill-proposals/{id}/approve",
        "core crew_skill_proposal_approve: Preview; a person approves an open proposal at the revision seen, only while every source lesson is still active and visible, 1 to 600 secret-scanned characters; writes the local skill, then the approval and its audit row in one transaction; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/skill-proposals/{id}/dismiss",
        "core crew_skill_proposal_dismiss: Preview; a person dismisses an open proposal at the revision seen, the row kept so the pattern is not offered again, audited in the same transaction; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/worker-provider/set",
        "core crew_set_worker_provider: a person's per-project choice of same_as_lead or any, a known project, audited in the same transaction; it changes where later work runs and never an engine a task already has; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/profile/apply",
        "core apply_profile_to_crew: a person applies an execution profile to a crew, a copy and never a link; a profile that grants full access or Autopilot Full needs its grant codes acknowledged or answers confirm_required and applies nothing; the audit row first in the same transaction; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/flow/tasks/{id}/artifacts/prune",
        "core prune_crew_task_artifacts: Preview, valid closed task id and closed linked fix tasks only, deletes local PNG/log blobs without following symlinks and records crew_artifact_prunes + audit row; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/lead/{thread_id}/close",
        "core crew_close_lead: Preview; every non-final task the thread leads is cancelled one by one through the audited cancel with a fixed reason, ids only in the answer; one that ended meanwhile is skipped and one that could not be stopped is named and the loop goes on; the thread's own close or archive proceeds either way; no agent tool reaches it; local only",
    ),
    (
        "PUT",
        "/api/crew/settings",
        "core crew_save_global_settings: Preview, person transport, validates parallel cap, turn budget, and roster, audited in same transaction; local only",
    ),
    (
        "PUT",
        "/api/crew/settings/default-roster/bots/{bot_id}/selection",
        "core crew_save_global_bot_selection: Preview, person transport, local only, default-roster bot, version 2 record validated against the provider's authoritative live list (422 unsupported_option names offered values), legacy fields mirrored in global defaults; local only",
    ),
    (
        "DELETE",
        "/api/crew/settings/default-roster/bots/{bot_id}/selection",
        "core crew_clear_global_bot_selection: Preview, person transport, local only, default-roster bot, clears only the version 2 record so legacy fields resolve again; local only",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/futures",
        "Crew Futures: person key, local only, Preview, acknowledge legacy enable requests and reject disable requests",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/preview",
        "Crew Futures: person key, local only, Preview, freeze a bounded experiment in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/rehearsal",
        "Crew Futures: person key, local only, Preview, run a bounded disposable SQLite future-state rehearsal",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/start",
        "Crew Futures: person key, local only, Preview, start only the matching frozen input",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/decide",
        "Crew Futures: person key, local only, Preview, record an owner choice against the current input digest",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/cancel",
        "Crew Futures: person key, local only, Preview, cancel one experiment belonging to this project",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/futures/{experiment}",
        "Crew Futures: person key, local only, Preview, delete a stopped experiment belonging to this project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/time-machine/replay",
        "core crew_time_machine_replay: Preview, person transport, trusted Git project, bounded disposable clone replay with zero source history mutation; local only",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/profile",
        "core crew_save_project_profile: Preview, person transport, known project, enforces Region A transitions, StrictDepthOne max_depth=1, and NoSilentModelSwap, audited in same transaction; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/profile",
        "core crew_reset_project_profile: Preview, person transport, known project, deletes the saved profile so the project reads global defaults again, audited in the same transaction; local only",
    ),
    (
        "PUT",
        "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
        "core crew_save_bot_selection: Preview, person transport, local only, known project and bot, version 2 record with non-empty provider, model/effort/options validated against the provider's authoritative live list (422 unsupported_option names offered values), legacy provider/model/effort mirrored for older readers and rollback, audited profile save; no agent tool",
    ),
    (
        "DELETE",
        "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
        "core crew_clear_bot_selection: Preview, person transport, local only, known project and bot, clears only the version 2 record so the legacy fields resolve again; no agent tool",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/profile/probe",
        "core crew_probe_project_profile: Preview, person transport, known project, probes installed/signed-in providers and repo stack into Proposed state, audited in same transaction; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/channel/post",
        "core crew_post_thread_channel: Preview, person transport, enforces SetupGate, NoSilentModelSwap, and DeterministicFirst routing; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/bots/{bot_id}/messages",
        "core crew_send_direct_bot_message: Preview, person transport, fresh parent/project/roster/Ready checks, one durable message id per client id, explicit action only, no Chief turn or wake, no permission/model/lease override; local only",
    ),
    (
        "PATCH",
        "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}",
        "core crew_edit_direct_bot_message: Preview, person transport, parent conversation only, own bot's queued message only, prompt validated like a direct send, edits only the waiting scheduler/persisted queue prompt and never an active or started item; local only",
    ),
    (
        "DELETE",
        "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}",
        "core crew_remove_direct_bot_message: Preview, person transport, parent conversation only, own bot's queued message only, removes the waiting scheduler/persisted queue item and marks the message declined with the removed-before-start reason, idempotent only on that removed record, never touches a started task or claims delivery; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/bots/{bot_id}/stop",
        "core crew_stop_thread_bot: Preview, person transport, stops only the targeted bot's worker run and pauses/settles its drain slot; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/goal",
        "core crew_control_goal: Preview, person transport, pauses, resumes or stops the current goal by ID; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/goal/start",
        "core prepare_crew_goal: Preview, person transport, trusted interactive Team thread with Full Autopilot; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions",
        "core crew_record_decision: Preview, person transport, trusted project, secret-screened, audited before mutation, idempotent save; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/supersede",
        "core crew_supersede_decision: Preview, person transport, trusted project, atomic predecessor supersession, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/evidence",
        "core crew_attach_decision_evidence: Preview, person transport, trusted project, revision-bound evidence attachment, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/intent-debug",
        "core crew_decision_intent_debug: Preview, person transport, trusted project, strictly read-only architectural intent investigation with human_amendment_required=true and zero mutation; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/decisions/{decision_id}",
        "core crew_delete_decision: Preview, person transport, trusted project, cascading hard delete, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/session/deliverables",
        "core crew_present_deliverable: Preview, person transport, parent conversation only, task must be a finished work attempt or finished Crew task owned by this conversation, path must be an observed changed file or inside the declared write scope, workspace-relative and inside the checkout with no `..` or symlink escape, stores name/size/sha256 only, capped per conversation; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/session/restore/select",
        "core crew_context_restore_select: Preview, trusted project, parent conversation, known worker of this conversation, latest completed compaction episode only, explicit recorded candidate ids and exact source digests re-verified at apply, 1..=8 items / 4 KiB item / 12 KiB block caps rejected over-cap, secret-bearing items omitted, one pending selection per episode, plan items routed through F5, metadata-only requested event, never starts or queues a run; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/session/restore/cancel",
        "core crew_context_restore_cancel: Preview, trusted project, parent conversation, known worker of this conversation, latest completed compaction episode only, cancels one pending selection idempotently by selection_id, never cancels an applied restore, audited metadata only, never starts or queues a run; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/session/deliverables/remove",
        "core crew_remove_deliverable: Preview, person transport, parent conversation only, workspace-relative path, idempotent removal of one presented row; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/always-on/observations/{obs_id}/dismiss",
        "core crew_dismiss_always_on_observation: Preview, person transport, trusted project, audited before mutation, never starts an agent; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality",
        "core create_reality_run: Preview, person transport, trusted project, creates isolated parallel reality run with frozen baseRevision/fixtureDigest, secret screened, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality/{run_id}/bind",
        "core crew_counterexample_bind_reality: Preview, person transport, trusted project, binds settled Counterexamples comparison to proposed Reality run, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality/{run_id}/import",
        "core import_counterexample_measurements: Preview, person transport, trusted project, verifies independent gates if provided and imports bound comparison measurements without accepting caller scores; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality/{run_id}/cancel",
        "core cancel_reality_run: Preview, person transport, trusted project, reversible cancel preserving isolated candidate branches, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workspaces/grants",
        "core grant_role_app_access: Preview, person transport, trusted project, fail-closed expiring role grant, Reviewer strictly read-only, audited before mutation; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/grants/{grant_id}",
        "core revoke_role_grant: Preview, person transport, trusted project, revokes an expiring role grant immediately, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover",
        "core crew_take_workspace_control: Preview, person transport, trusted project, epoch-gated in-memory browser human takeover, audited before status change; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover/heartbeat",
        "core crew_heartbeat_workspace_control: Preview, person transport, trusted project, renews the epoch-gated browser human takeover dead-man's switch; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover",
        "core crew_release_workspace_control: Preview, person transport, trusted project, releases epoch-gated browser human takeover, audited before status change; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/{workspace_id}",
        "core teardown_role_workspace: Preview, person transport, trusted project, tears down role workspace and revokes active grants, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/policy",
        "core crew_set_fallback_policy: Preview, person transport, trusted project, strict NoSilentModelSwap default or explicit authorized fallback targets, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/resume",
        "core crew_resume_worker_checkpoint: Preview, person transport, trusted project, explicit owner confirmation to resume a paused worker checkpoint, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/abandon",
        "core crew_abandon_worker_checkpoint: Preview, person transport, trusted project, marks a worker checkpoint abandoned, audited before mutation; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/continuity/holds/{hold_id}",
        "core crew_clear_provider_hold: Preview, person transport, trusted project, clears a persisted provider hold early, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/routines",
        "core create_crew_routine_chain: Preview, person transport, trusted project, static DAG cycle rejection, quiet hours validation, fail-closed approval, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/routines/{routine_id}/approve",
        "core approve_crew_routine_chain: Preview, person transport, trusted project, approves PausedForApproval receipt, executes deterministic action, continues linked chain without bypassing downstream approval, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/routines/{routine_id}/link",
        "core link_crew_routine_chain: Preview, person transport, trusted project, links next routine step with static cycle rejection, audited before mutation; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/routines/{routine_id}",
        "core delete_crew_routine_chain: Preview, person transport, trusted project, audited before deletion; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workflows/{workflow_id}",
        "core crew_delete_project_workflow: Preview, person transport, local only, project-scoped delete, 404 for an unknown or other-project workflow",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/preview",
        "core create_workflow_change_proposal: Preview, person transport, local only, secret-screened, policy-capped, stages pending diff without mutating live settings",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/apply",
        "core apply_workflow_change_proposal: Preview, person transport, local only, actor_is_person=true, optimistic revision + ledger baseline check, returns undo_token",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/reject",
        "core reject_workflow_change_proposal: Preview, person transport, local only, actor_is_person=true, marks pending proposal rejected without mutating live settings",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/undo",
        "core undo_workflow_change_proposal: Preview, person transport, local only, actor_is_person=true, verifies undo_token and revision, reverts as new monotonic revision",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/features",
        "core register_feature_health: Preview, person transport, trusted project, secret-screened, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/features/{feature_id}/watcher",
        "core set_feature_watcher_enabled: Preview, person transport, trusted project, toggles watcher while preserving all evidence, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/features/{feature_id}/repair",
        "core request_bounded_repair_for_feature: Preview, person transport, trusted project, caps attempts per revision and records a bounded repair proposal and Inbox item, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/watcher",
        "core set_all_feature_watchers_enabled: Preview, person transport, trusted project, batch pauses or resumes all feature watchers atomically while preserving evidence, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/design-frames",
        "core record_design_frame_change: Preview, person transport, trusted project, bounded secret-screened frame list and revision, marks only matching watched features AtRisk, records per-frame DesignDrift observations and routes DesignChange routines without bypassing approval or quiet hours; local only",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/maintenance/policy",
        "core set_autonomous_maintenance_policy: Preview, person transport, trusted project, validates policy limits before save and cancels active jobs when paused, revoked, or off; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/pause",
        "core pause_autonomous_maintenance: Preview, person transport, trusted project, emergency pause updates policy hold and cancels active autonomous jobs; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/revoke",
        "core revoke_autonomous_maintenance: Preview, person transport, trusted project, emergency revocation permanently blocks dispatch and cancels active jobs; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/trigger",
        "core trigger_autonomous_maintenance: Preview, person transport, trusted project, policy-gated dispatch with deduplication, hold deferral, and repair cap enforcement; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality/{run_id}/complexity",
        "core crew_reality_evaluate_complexity: Preview, person transport, trusted project, read-only complexity evaluation with tri-state verdict and human_adoption_required preserved; local only",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/stop-all",
        "core crew_stop_all_thread_bots: Preview, person transport, cancels all active bot runs on the thread, clears queued bot tasks and wakes, and resets ThreadChannelService::stop_all; local only",
    ),
    (
        "PUT",
        "/api/crew/threads/{id}/comms-mode",
        "core set_thread_chief_comms_mode: Preview, person transport, rejects subagent/worker threads, audits crew.chief_comms.mode_changed before persisting or clearing the per-thread Chief communication mode override; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals",
        "core propose_project_rule_from_correction: Preview, person transport, validates project ownership, provenance, secret scan, and authority-escalation guard; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/approve",
        "core approve_proposed_rule: Preview, person transport, verifies project ownership, human-only approval with optimistic rev check and conflict/escalation guards; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/reject",
        "core reject_proposed_rule: Preview, person transport, verifies project ownership, human-only rejection with optimistic rev check and secret-scanned reason; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/disable",
        "core retire_proposed_rule: Preview, person transport, verifies project ownership, human-only disable/retire of an active rule with optimistic rev check; local only",
    ),
];
