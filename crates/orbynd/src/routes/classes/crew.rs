//! Crew `Person` route table for `routes::classes`.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/crew/capacity/settings",
        "Crew write behind local_only: a project's review limit, sampling and whether new low-priority starts may pause",
    ),
    (
        "POST",
        "/api/crew/capacity/tasks/{id}",
        "Crew write behind local_only: a task's priority and whether Crew began it, which decides if a start can pause",
    ),
    (
        "POST",
        "/api/crew/oracle/settings",
        "Crew write behind local_only: per-project independent oracle opt-in settings and merge gating",
    ),
    (
        "POST",
        "/api/crew/oracle/tasks/{id}/run",
        "Crew write behind local_only: person-triggered read-only independent oracle run on a passed task",
    ),
    (
        "POST",
        "/api/crew/approvals/second-engine/{id}/dismiss",
        "Crew write behind local_only: dismisses a second-engine notice",
    ),
    (
        "POST",
        "/api/crew/approvals/{id}/approve-once",
        "Crew write behind local_only: approve-once for a held command; also needs the desktop presence nonce",
    ),
    (
        "POST",
        "/api/crew/approvals/{id}/deny",
        "Crew write behind local_only: the person denies a held command",
    ),
    (
        "POST",
        "/api/crew/approvals/{id}/dismiss",
        "Crew write behind local_only: the person dismisses a held command",
    ),
    (
        "POST",
        "/api/crew/autopilot/areas/follow",
        "Crew write behind local_only: returns an area to the mode's default",
    ),
    (
        "POST",
        "/api/crew/autopilot/areas/override",
        "Crew write behind local_only: saves a per-area override of Autopilot's autonomy",
    ),
    (
        "POST",
        "/api/crew/autopilot/confirm",
        "Crew write behind local_only: the person's consent for an Autopilot mode",
    ),
    (
        "PUT",
        "/api/crew/autopilot/mode",
        "Crew write behind local_only: sets how far Autopilot may act",
    ),
    (
        "POST",
        "/api/crew/autopilot/digest/schedule/set",
        "Crew write behind local_only: the person's daily digest send time",
    ),
    (
        "POST",
        "/api/crew/autopilot/merge-queue/{task_id}/resolve",
        "Crew write behind local_only: the person rejects or retries a forge merge that needs one",
    ),
    (
        "POST",
        "/api/crew/autopilot/review/{task_id}/comment",
        "Crew write behind local_only: the person's review comment on a finished task",
    ),
    (
        "POST",
        "/api/crew/autopilot/review/{task_id}/looks-good",
        "Crew write behind local_only: the person's sign-off on a reviewed task",
    ),
    (
        "POST",
        "/api/crew/autopilot/review/{task_id}/revert",
        "Crew write behind local_only: the person reverts a task's change",
    ),
    (
        "POST",
        "/api/crew/background/create",
        "Crew write behind local_only: creates a background worker",
    ),
    (
        "POST",
        "/api/crew/background/runs/{id}/acknowledge",
        "Crew write behind local_only: the person settles one background review that waits; the wait clears and the run keeps its reason, state, stop reason and spend",
    ),
    (
        "POST",
        "/api/crew/background/{id}/delete",
        "Crew write behind local_only: deletes a background worker",
    ),
    (
        "POST",
        "/api/crew/background/{id}/disable",
        "Crew write behind local_only: disables a background worker",
    ),
    (
        "POST",
        "/api/crew/background/{id}/enable",
        "Crew write behind local_only: enables a background worker",
    ),
    (
        "POST",
        "/api/crew/background/{id}/run-now",
        "Crew write behind local_only: the person starts one run of a background worker",
    ),
    (
        "POST",
        "/api/crew/background/{id}/update",
        "Crew write behind local_only: edits a background worker",
    ),
    (
        "POST",
        "/api/crew/backtest/settings",
        "Crew write behind local_only: the person saves opt-in per-project reviewer backtest lanes, history window and per-engine token budgets",
    ),
    (
        "POST",
        "/api/crew/backtest/start",
        "Crew write behind local_only: the person starts a reviewer backtest with a token budget per engine; one at a time",
    ),
    (
        "POST",
        "/api/crew/backtest/{id}/stop",
        "Crew write behind local_only: the person asks a running reviewer backtest to stop",
    ),
    (
        "POST",
        "/api/crew/escapes/mark",
        "Crew write behind local_only: the person marks a merge as an escape, which confirms it at once",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/confirm",
        "Crew write behind local_only: the person confirms a possible escape; only a person can",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/dismiss",
        "Crew write behind local_only: the person dismisses a possible escape",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/gap",
        "Crew write behind local_only: the person sets an escape's test gap or tooling gap",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check",
        "Crew write behind local_only: the person proposes a test-only check for a confirmed escape; nothing runs",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check/accept",
        "Crew write behind local_only: the person accepts a proposed check; the only escape route that starts a worker",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check/retry",
        "Crew write behind local_only: the person sends a failed check back to a proposal; starts nothing",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check/withdraw",
        "Crew write behind local_only: the person withdraws a check that is not merged",
    ),
    (
        "POST",
        "/api/crew/escapes/{id}/check/approve",
        "Crew write behind local_only: the person approves the exact change a proof may run on a machine that cannot restrict it",
    ),
    (
        "POST",
        "/api/crew/lessons",
        "Crew write behind local_only: the person adds a lesson by hand, for one repository or every one",
    ),
    (
        "PATCH",
        "/api/crew/lessons/{id}",
        "Crew write behind local_only: the person edits a lesson's text; the path scan and the version as seen apply",
    ),
    (
        "DELETE",
        "/api/crew/lessons/{id}",
        "Crew write behind local_only: the person deletes a lesson, which stays undoable for 10 s",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/disable",
        "Crew write behind local_only: the person turns one lesson off",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/enable",
        "Crew write behind local_only: the person turns one lesson back on",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/undo",
        "Crew write behind local_only: the person restores a lesson inside its 10 s Undo",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/promote",
        "Crew write behind local_only: the person promotes a repository lesson to global; a path-naming one is refused",
    ),
    (
        "POST",
        "/api/crew/lessons/{id}/demote",
        "Crew write behind local_only: the person moves a global lesson back to one repository",
    ),
    (
        "PUT",
        "/api/crew/lessons/settings",
        "Crew write behind local_only: the person's per-repository use-lessons switch",
    ),
    (
        "POST",
        "/api/crew/skill-proposals/{id}/approve",
        "Crew write behind local_only: the person approves an open skill proposal and writes the local skill",
    ),
    (
        "POST",
        "/api/crew/skill-proposals/{id}/dismiss",
        "Crew write behind local_only: the person dismisses an open skill proposal",
    ),
    (
        "POST",
        "/api/crew/guard/targets/add",
        "Crew write behind local_only: adds a protected target to the guard",
    ),
    (
        "POST",
        "/api/crew/guard/targets/{id}/remove",
        "Crew write behind local_only: removes a protected target (lane) from the guard",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/pinned-ref/confirm",
        "Crew write behind local_only: the person confirms the project's default-branch commit that class rules are read from",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/pinned-ref/reset",
        "Crew write behind local_only: the person clears the project's remembered default-branch commit",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/worker-provider/set",
        "Crew write behind local_only: the person chooses whether a project's workers stay on the lead's provider or may go to any allowed one",
    ),
    (
        "PUT",
        "/api/crew/settings",
        "Crew write behind local_only: the person updates global Crew defaults and default bot roster",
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
        "Crew Counterexamples: person key, local only, Preview, create a declarative scenario in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/revise",
        "Crew Counterexamples: person key, local only, Preview, append one scenario revision",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/accept",
        "Crew Counterexamples: person key, local only, Preview, accept a draft scenario version",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/retire",
        "Crew Counterexamples: person key, local only, Preview, retire the current scenario version",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/run",
        "Crew Counterexamples: person key, local only, Preview, admit one bounded run for the current scenario version",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/runs/{run}/cancel",
        "Crew Counterexamples: person key, local only, Preview, cancel a live run and signal its runner",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/assign",
        "Crew Counterexamples: person key, local only, Preview, assign one repair owner and an independent verifier",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/verify",
        "Crew Counterexamples: person key, local only, Preview, record an independent verification verdict",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/dismiss",
        "Crew Counterexamples: person key, local only, Preview, dismiss a finding without recording policy",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons",
        "Crew Counterexamples: person key, local only, Preview, start a four-version comparison over relevant candidate pairs",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/decide",
        "Crew Counterexamples: person key, local only, Preview, answer a comparison question; only choosing fix 1 or fix 2 records a project rule",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions",
        "Crew Decisions: person key, local only, Preview, record a versioned project decision in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/supersede",
        "Crew Decisions: person key, local only, Preview, supersede an active decision version atomically",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/evidence",
        "Crew Decisions: person key, local only, Preview, attach revision-bound verification evidence to a decision",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/decisions/{decision_id}",
        "Crew Decisions: person key, local only, Preview, hard-delete a project decision and cascade derived rows",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/policy",
        "Crew Continuity: person key, local only, Preview, configure strict or explicitly authorized fallback targets for a bot in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/resume",
        "Crew Continuity: person key, local only, Preview, explicitly resume a paused worker checkpoint",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/abandon",
        "Crew Continuity: person key, local only, Preview, abandon a worker checkpoint",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/continuity/holds/{hold_id}",
        "Crew Continuity: person key, local only, Preview, clear a persisted provider hold early",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/profile",
        "Crew write behind local_only: the person confirms or updates a project's Crew profile and bot roster",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/profile",
        "Crew write behind local_only: the person resets a project's Crew profile to the global defaults",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/profile/probe",
        "Crew write behind local_only: the person triggers SetupProber to propose a project's Crew profile",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/channel/post",
        "Crew write behind local_only: the person posts and routes a message through a Chief of Staff thread channel",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/bots/{bot_id}/stop",
        "Crew write behind local_only: the person stops one delegated Crew bot on a thread without cancelling Chief of Staff",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/goal",
        "Crew write behind local_only: a person pauses, resumes or stops the identified goal in a Team thread",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/goal/start",
        "Crew write behind local_only: a person admits a goal in an interactive Team thread without changing permissions",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/stop-all",
        "Crew write behind local_only: the person stops all delegated Crew bots and clears queued bot tasks on a thread",
    ),
    (
        "POST",
        "/api/crew/flow/findings/{id}/dismiss",
        "Crew write behind local_only: the person dismisses a finding as not a problem with an optional one-line reason",
    ),
    (
        "POST",
        "/api/crew/flow/messages/send",
        "Crew write behind local_only: the person sends a message directly to a worker lane",
    ),
    (
        "POST",
        "/api/crew/flow/tasks/{id}/lanes",
        "Crew write behind local_only: the person adds or queues a review lane with optional focus, engine and tier",
    ),
    (
        "POST",
        "/api/crew/flow/tasks/{id}/lanes/cancel",
        "Crew write behind local_only: the person cancels a person-added review lane",
    ),
    (
        "POST",
        "/api/crew/review/{task_id}/consent",
        "Crew write behind local_only: the person consents once or waits for a same-engine reviewer",
    ),
    (
        "POST",
        "/api/crew/review/{task_id}/remove-lane",
        "Crew write behind local_only: the person removes an unlocked review lane with a reason",
    ),
    (
        "POST",
        "/api/crew/settings/engine-tiers/save",
        "Crew write behind local_only: the person assigns ACP engines to tiers",
    ),
    (
        "POST",
        "/api/crew/flow/tasks/{id}/artifacts/prune",
        "Crew write behind local_only: the person prunes local artifact blobs of a closed task while keeping their hashes",
    ),
    (
        "POST",
        "/api/crew/lead/{thread_id}/close",
        "Crew write behind local_only: closing a lead thread stops the live tasks it leads",
    ),
    (
        "POST",
        "/api/crew/tasks",
        "Crew write behind local_only: the person starts a task from their own brief, with optional terminal-block evidence",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/cancel",
        "Crew write behind local_only: the person stops a task",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/merge",
        "Crew write behind local_only: merge release: the person's release of a task's change",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/rerun-checks",
        "Crew write behind local_only: the person's re-run of a task's checks",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/prove-head",
        "Crew write behind local_only: the person's proof of a task's checks on its pull request's current head",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/checks",
        "Crew write behind local_only: the person saves a new persistent check definition from a closed task's report",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/checks/{check}/decide",
        "Crew write behind local_only: the person passes or denies a manual check that holds the task",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/retry-elsewhere",
        "Crew write behind local_only: the person's retry of a task that could not start, on another engine",
    ),
    (
        "POST",
        "/api/crew/tasks/{id}/reassign",
        "Crew write behind local_only: the person's drop of a task that could not start onto an engine chip, which starts it again on that engine",
    ),
    (
        "POST",
        "/api/crew/needs-you/answer",
        "Crew write behind local_only: the person answers an open worker crew_ask question directly from Needs you",
    ),
    (
        "POST",
        "/api/crew/profile/apply",
        "applies a profile to a crew, which can raise its permission mode and Autopilot mode",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/always-on/observations/{obs_id}/dismiss",
        "Crew Always-On: person key, local only, Preview, dismiss an always-on observation for a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workspaces/grants",
        "Crew Workspaces: person key, local only, Preview, create an expiring fail-closed role app grant",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/grants/{grant_id}",
        "Crew Workspaces: person key, local only, Preview, revoke a role app grant immediately",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover",
        "Crew Workspaces: person key, local only, Preview, acquire epoch-gated human browser control",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover",
        "Crew Workspaces: person key, local only, Preview, release human browser control",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/{workspace_id}",
        "Crew Workspaces: person key, local only, Preview, tear down an isolated role workspace and revoke its role grants",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality",
        "Crew Reality: person key, local only, Preview, create an isolated parallel reality comparison run with frozen base and fixture",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality/{run_id}/evaluate",
        "Crew Reality: person key, local only, Preview, record a candidate evaluation and deterministically compare candidates",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality/{run_id}/cancel",
        "Crew Reality: person key, local only, Preview, cancel a parallel reality comparison run preserving isolated branches",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/routines",
        "Crew Routines: person key, local only, Preview, register a conditional routine chain with static cycle rejection",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/routines/{routine_id}",
        "Crew Routines: person key, local only, Preview, delete a conditional routine chain",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/features",
        "Crew Maintenance: person key, local only, Preview, register feature health with evidence-backed status",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/features/{feature_id}/watcher",
        "Crew Maintenance: person key, local only, Preview, enable or disable a feature watcher while preserving evidence",
    ),
];
