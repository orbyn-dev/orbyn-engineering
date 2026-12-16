/// The guard of each state-changing route, as `(method, path, guard)`. The paths are `orbyn_core::crew::changes::STATE_CHANGING`
/// with `{id}` for the task; the route-table test checks the two agree and that every route is listed there or in `READS`.
#[cfg(test)]
pub const GUARDS: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/crew/approvals/second-engine/{id}/dismiss",
        "core autopilot_dismiss_second_engine_notice: Preview, durable idempotent dismissal; never approves or retries; local only",
    ),
    (
        "POST",
        "/api/crew/settings/engine-tiers/save",
        "core crew_set_engine_tiers: local only, person transport, revision compare-and-swap, exact configured ACP engine ids, unique entries, exactly one visible marked default, expected_default_model precondition independently checked by core, native and unavailable engines refused; clear restores builder-only; no agent tool",
    ),
    (
        "POST",
        "/api/crew/capacity/settings",
        "core crew_set_capacity_settings: Preview, limit of at least 1, sampling, pause_enabled (off by default); audit row in the same transaction; no agent tool; local only",
    ),
    (
        "POST",
        "/api/crew/capacity/tasks/{id}",
        "core crew_set_task_capacity: Preview, an existing task, priority and/or crew_started, nothing else; no agent tool; local only",
    ),
    (
        "POST",
        "/api/crew/flow/tasks/{id}/lanes",
        "core crew_add_review_lane: local only, person transport, Preview, valid role/lane and optional bounded instructions/engine/tier/when, secret/leak screened, standard tier refused on security or locked lanes, distinct-engine 409 conflict, 64-lane cap, removed/merged/stopped/cancelled 409 refused, audited in same transaction; no model tool",
    ),
    (
        "POST",
        "/api/crew/flow/tasks/{id}/lanes/cancel",
        "core crew_cancel_added_lane: local only, person transport, Preview, cancels only a person-added lane (never waives repo-rule or default lanes), cancels non-final launched task via audited cancel, audited in same transaction; no model tool",
    ),
    (
        "POST",
        "/api/crew/oracle/settings",
        "core crew_set_oracle_settings: Preview, per-project opt-in oracle settings (default Off), validated command/engine and rounds, audited in the same transaction; no agent tool; local only",
    ),
    (
        "POST",
        "/api/crew/oracle/tasks/{id}/run",
        "core crew_run_oracle_for_task: Preview, read-only independent oracle run on a passed task's candidate commit in a scratch checkout, audited; no agent tool; local only",
    ),
    (
        "POST",
        "/api/crew/review/{id}/consent",
        "core crew_review_consent: local only, person transport, exact pending request id with pinned head and round, once or wait, ten-minute expiry, atomic single consumption; no client actor or grant flag; no model tool",
    ),
    (
        "POST",
        "/api/crew/review/{id}/remove-lane",
        "core crew_remove_review_lane: local only, person transport, nonempty bounded reason, required lane from pinned base or default risk lanes, locked lane refused, durable waiver and audit, never clears findings; no model tool",
    ),
    (
        "POST",
        "/api/crew/flow/findings/{id}/dismiss",
        "core crew_dismiss_finding: local only, person transport, optional one-line bounded reason, finding is not from a finding_check second review, durable immutable dismissal and audit row first, never runs a model; no model tool",
    ),
    (
        "POST",
        "/api/crew/flow/messages/send",
        "core crew_send_lane_message: local only, person transport, Preview, active worker target only (rejects all/core/person/ended), H1 key-leak and H2 secret refusal, audited; no hop limit",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/merge",
        "core forge queue: stored task/project target, person-owned CI policy, pinned head/base, durable effect reconciliation; person release, local only",
    ),
    (
        "PUT",
        "/api/crew/autopilot/mode",
        "core set_crew_autopilot_mode: a repository must be a project, a crew must have a task, the person's choice only; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/digest/schedule/set",
        "core crew_set_digest_schedule: the person's daily digest send time as HH:MM and the UTC offset their local time was in when they saved it, shape-checked by the preference catalog; one person-level preference, no notification is sent by it; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/confirm",
        "core set_crew_autopilot_mode keeping the default as it is; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/merge-queue/{id}/resolve",
        "core crew_forge_resolve: a person's answer for a forge merge that needs one, reject or retry, the intent as seen (else stale); the forge is read first and a PR already merged by hand is recorded as merged instead; the audit row first, in one transaction with the intent and its queue entry; no write is ever sent to the forge; retry is refused after a merge request, and a reject then stays reconcilable; no agent tool can reject or retry (the lead's merge tool only records a merge the forge already shows); local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/review/{id}/looks-good",
        "core crew_answer_review: the stored merge, the whole commit the person saw, one answer at a time; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/review/{id}/comment",
        "core crew_answer_review: the stored merge, the whole commit the person saw, 1 to 2000 characters, redacted; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/review/{id}/comment-preview",
        "core autopilot_comment_preview: the brief a comment would give the fix task, built by the function the comment answer uses, for the stored merge and the whole commit the person saw; reads only, nothing is stored, started or logged; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/review/{id}/revert",
        "core crew_answer_review revert. Local merge: made in a scratch checkout that is removed after, the repository's own checks, later merges, branch held and not checked out, compare-and-swap, nothing pushed. Forge merge: queues the verified corrective PR for the person's merge route, which pushes that exact commit (never forced) and opens the PR; the correction checkout is kept until it completes and no review reads it; the audit row first; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/areas/override",
        "core autopilot_area_override: keep_ceiling or off only, never above the ceiling, acknowledged, the record as seen (else stale), audit row first in the same transaction as the area event and mode row, the same choice twice records nothing; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/areas/follow",
        "core autopilot_area_follow: ends a person's override and nothing else, the record as seen when given (else stale), audit row first in the same transaction as the area event and mode row, idempotent; local only",
    ),
    (
        "POST",
        "/api/crew/approvals/{id}/approve-once",
        "core autopilot_approve_once: a desktop shell, the person's grant for this hold as it stands (x-orbyn-confirm), used up; the hold open, its task running, the command read whole, the always-denied list again, one decision; local only",
    ),
    (
        "POST",
        "/api/crew/approvals/{id}/deny",
        "core autopilot_deny_held: one decision per hold, a ledger row; only ever refuses; local only",
    ),
    (
        "POST",
        "/api/crew/approvals/{id}/dismiss",
        "core autopilot_dismiss_held: one decision per hold, a ledger row; only ever hides; local only",
    ),
    (
        "POST",
        "/api/crew/background/create",
        "core background_create: a live project, bounded name, run budget, daily per-engine budget with the person's UTC offset, and trigger settings of the trigger's own kind, redacted (a watch command also screened), created off, audited in the same transaction; local only",
    ),
    (
        "POST",
        "/api/crew/background/{id}/update",
        "core background_update: the name and trigger only (project, template and budget are fixed, also by the table), redacted (a watch command also screened), audited in the same transaction; local only",
    ),
    (
        "POST",
        "/api/crew/background/{id}/enable",
        "core background_set_enabled: the person's switch, audited in the same transaction; starts nothing, no trigger fires; local only",
    ),
    (
        "POST",
        "/api/crew/background/{id}/disable",
        "core background_turn_off: stops a run in progress with the reason disabled and cancels its worker's task, audited in the same transaction; local only",
    ),
    (
        "POST",
        "/api/crew/background/{id}/delete",
        "core background_delete: refused only while a run is in progress; its runs and waiting reviews are removed with the crew and counted in the audit row, which stays; local only",
    ),
    (
        "POST",
        "/api/crew/background/{id}/run-now",
        "core crew_background_run_now: the manual event. Preview, an enabled crew whose trigger kind can start, no run in progress, a trusted project and a ready engine; starts one run through crew_start as a Low Crew-started task (review capacity may pause it) and returns the run; nothing is stored when it is refused; local only",
    ),
    (
        "POST",
        "/api/crew/background/runs/{id}/acknowledge",
        "core background_acknowledge_review: the person settles one background review that waits. Preview, a run whose review is waiting, the audit row first in the same transaction; the wait clears and the run keeps its reason, state, stop reason and spend; a run that is not waiting is refused plainly and nothing is written; local only",
    ),
    (
        "POST",
        "/api/crew/tasks",
        "core crew_start_from_brief: Preview, a trusted project, a one-line goal of 1 to 200 characters, a brief of 1 to 8000 and evidence read server-side from a terminal block of the same project (another project's thread, an unknown thread, terminal or block, and a still-running block are one not_found), redacted and cut to 16 KiB; a known crew profile (checking seen_revision, ack_grants, and project engine availability), everything secret-scanned and redacted before storage; one start per project per 5 seconds (409 too_soon); a Medium person-started task through the router whose key is the project's writable files and a size cap; audit ids and counts only; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/cancel",
        "core crew_cancel_task: the person's stop button; the intent audit row before any effect, the worker's engine stopped and confirmed (else the state is kept and a failed-attempt row is written), then the state and its row in one transaction; already cancelled answers already and writes nothing; passed or stopped is a conflict; optional reason 1 to 200 characters, redacted; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/guard/targets/add",
        "core guard_target_add: a bare name or *.suffix, no secret, at most 200 entries, audited in the same transaction before the entry; adding a safe target loosens the guard and needs the person's presence grant (x-orbyn-confirm); local only",
    ),
    (
        "POST",
        "/api/crew/guard/targets/{id}/remove",
        "core guard_target_remove: audited in the same transaction before the removal; removing a prod target loosens the guard and needs the person's presence grant (x-orbyn-confirm); local only",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/retry-elsewhere",
        "core crew_retry_elsewhere: the person's retry of a task whose worker never ran (a start refusal); the task must derive as could-not-start (no report, no evidence) and another engine must be on and allowed to run workers (409 task_busy otherwise), then the person's cancel with its audit rows and a message to the lead to start it again; no body; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/reassign",
        "core crew_reassign: reassigns a task that could not start or an active non-final task (not a final task or background run) to the engine named in the body; that engine must be on, signed in, not reviewer_only, allowed to run crew workers, and not the current/refusing engine (409 task_busy otherwise); preserves task history via the person's cancel and notifies the lead; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/needs-you/answer",
        "core crew_answer_bus_question: Preview, non-empty bounded reply (1 to 4000 characters), secret-scanned and key-checked (H2/H1), open worker crew_ask question addressed to lead on a live task, stamped as Lead answer with audit row first, wakes any paused crew_ask call directly and otherwise delivers to the worker; no agent tool; local only",
    ),
    (
        "POST",
        "/api/crew/needs-you/dismiss",
        "core crew_needs_you_dismiss: Preview, a dismissible kind only, the id must be a current item of that kind, the audit row first in the same transaction as the device-local dismissal keyed by the item's since; hides only that item and never touches the task, merge or run; local only",
    ),
    (
        "POST",
        "/api/crew/needs-you/notify",
        "core crew_needs_you_notify: Preview, at most 50 item refs; answers the ones that are current, undismissed items not announced yet at their current wait and marks them announced before the answer (first window wins); touches nothing behind the item; local only",
    ),
    (
        "POST",
        "/api/crew/autopilot/digest/claim",
        "core crew_digest_claim: Preview, no body; once per local day in the stored send-time offset, after the send time has passed and only when the digest is not quiet (a quiet day is not used up); answers the digest with the first caller and `claimed: false` for every later one; with no stored offset nothing is claimed; the row holds the day and the time only; touches no task, merge or run; local only",
    ),
    (
        "POST",
        "/api/crew/flow/runs/{id}/verify",
        "core crew_flow_run_verify: Preview, no body; read-only check of the task's stored Ed25519 run proof signature and object hashes on this device; answers verified with signed timestamp, mismatch or unsigned; local only",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/rerun-checks",
        "core crew_rerun_checks: the person's re-run of the key's checks only; the task must be passed, or stopped for a benign reason after its checks ran live (a safety stop is refused), with a key and a checkout, no live verification, no open worker run, no other re-run on the device and a 10 second gap per task (409 task_busy); the intent audit row before any command, every command screened by the always-denied list and the blast-radius guard (a refused check is not run), bounded in time, the outcome row after with counts only; no Evidence or Gate is stored; the answer has counts and the ids of refused checks, never a command, output or claim, and no state changes; optional reason 1 to 200 characters, redacted; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/prove-head",
        "core crew_prove_head: the person's proof of a passed task's checks on its pull request's current head; no body; the task must be passed with a key and a forge intent the forge numbered (422 unsupported), no live verification, re-run or other proof on the device and a 10 second gap per task (409 task_busy); the intent audit row first, then the forge is asked for the pull request through the origin the intent pinned (the same number, source and target, and open: else 409 task_busy), its head is fetched as an object only and checked out detached in a scratch folder of its own, never the person's checkout or the task's; every command of the key screened as a re-run's is, bounded in time, the outcome row after with counts and the head only; the Evidence is stored keyed to that head in its own table and never as the task's Evidence or Gate, and no state changes; the answer has counts, the head and the ids of refused checks, never a command, output or claim; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/checks",
        "core crew_add_task_check: the person saves a new persistent check definition from a closed task's report after a single confirmation dialog; Preview only, task must be final (409 task_busy if active), validates kind, proves, optional does_not_prove and typed params, refuses secrets, screens any command with N1-N10 and the blast-radius guard, enforces at most 50 saved checks per task, writes crew.task.add_check audit row and crew_task_checks row in one transaction; never modifies crew_answer_keys, crew_evidence or crew_gates and never re-runs checks or starts a worker; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/checks/{check}/decide",
        "core crew_decide_manual_check: the person's answer to a `manual` check of a task that waits for it; the task must be needs_person and the id must be a manual check of its key that is still waiting, else invalid; the audit row first, then the check's row from awaiting to passed or failed (a repeat writes nothing, the opposite is refused), then the person's own checks-stage Gate; when no check of the task waits any more it goes back to verifying and the key runs again in its own checkout, so a pass ends the task and a denial is the worker's reason through the ordinary loop guard; the answer is the checks still waiting; no command, output or key text reaches the caller; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/backtest/settings",
        "core crew_backtest_save_settings: Preview, a person's opt-in per-project settings in project_preferences (never synced); positive non-zero per-engine token caps (never summed), valid lane/engine/model triples, bounded history_days (1..=365), no money words, audit row crew.backtest.settings; local only",
    ),
    (
        "POST",
        "/api/crew/backtest/start",
        "core crew_backtest_start: a person's choice only; a request with a lane, an engine and a model each, a token budget for every engine (tokens per engine, never summed) and no other field, a review or check lane and never a builder, no money field; one run at a time (a second start while one runs is refused, check and insert in one transaction); refused while no replay engine is connected; no scheduler or tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/backtest/{id}/stop",
        "core crew_backtest_stop: a person's request; only records the ask, the run ends as stopped before its next replay and keeps what it replayed; a run that already ended is returned unchanged; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/pinned-ref/confirm",
        "core crew_confirm_pinned_ref: the default branch must still be the whole commit the person saw, else stale; the pin and its audit row in one transaction; no agent tool reaches it; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/pinned-ref/reset",
        "core crew_reset_pinned_ref: clears only this project's remembered default branch, audited in the same transaction; a later task reads the ref the checkout has then; no agent tool reaches it; local only",
    ),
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
        "/api/crew/projects/{id}/counterexamples/scenarios",
        "core crew_counterexample_create: Preview, person transport, trusted project, allowlisted declarative scenario only, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/revise",
        "core crew_counterexample_revise: Preview, person transport, trusted project, digest-bound append-only revision, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/accept",
        "core crew_counterexample_accept: Preview, person transport, trusted project, current digest only, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/retire",
        "core crew_counterexample_retire: Preview, person transport, trusted project, current digest only, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/run",
        "core crew_counterexample_start: Preview, person transport, trusted project, active scenario digest, one live run per project, bounded schedules only, capability-verified runner required; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/runs/{run}/cancel",
        "core crew_counterexample_cancel: Preview, person transport, cancels only a live run and signals its runner, never turns a late result into a pass; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/assign",
        "core crew_counterexample_assign_repair: Preview, person transport, one repair owner and a different independent verifier; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/verify",
        "core crew_counterexample_verify_finding: Preview, person transport, independent verdict bound to the finding digest, passing requires a passing run of the same scenario version; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/dismiss",
        "core crew_counterexample_dismiss_finding: Preview, person transport, digest-bound dismissal that records no policy; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons",
        "core crew_counterexample_compare_start: Preview, person transport, trusted project, scenario digest, relevant overlapping pairs only (at most four), capability-verified variant runner required, bounded repeats; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/decide",
        "core crew_counterexample_decide: Preview, person transport, trusted project, current digest only, one answer, stale evidence blocks choosing, only choosing fix 1 or fix 2 records a project decision atomically; local only",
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
        "DELETE",
        "/api/crew/projects/{id}/decisions/{decision_id}",
        "core crew_delete_decision: Preview, person transport, trusted project, cascading hard delete, audited before mutation; local only",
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
        "/api/crew/projects/{id}/reality/{run_id}/evaluate",
        "core crew_reality_project: Preview, person transport, trusted project, rejects caller-supplied measurements without mutation; local only",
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
        "DELETE",
        "/api/crew/projects/{id}/routines/{routine_id}",
        "core delete_crew_routine_chain: Preview, person transport, trusted project, audited before deletion; local only",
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
        "/api/crew/threads/{id}/stop-all",
        "core crew_stop_all_thread_bots: Preview, person transport, cancels all active bot runs on the thread, clears queued bot tasks and wakes, and resets ThreadChannelService::stop_all; local only",
    ),
];
