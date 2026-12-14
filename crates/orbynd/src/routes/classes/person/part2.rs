pub const ROWS: &[(&str, &str, &str)] = &[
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
        "/api/engine-host/{family}/restart",
        "restarts an engine host, which ends the runs on it and resets its crash history",
    ),
    (
        "POST",
        "/api/engine-host/{family}/stop",
        "stops an engine host, which ends the runs on it",
    ),
    (
        "POST",
        "/api/projects/{project_id}/engines/{engine}/notice/acknowledge",
        "the person's acknowledgement of an engine's one-time notice, which lets runs without approvals start in the project",
    ),
    (
        "POST",
        "/api/threads/{id}/send-without-approvals",
        "runs one turn on an engine that never asks, without the mode the thread saved",
    ),
    (
        "POST",
        "/api/engines/custom",
        "registers a program to run as an engine",
    ),
    (
        "DELETE",
        "/api/engines/custom/{id}",
        "removes an engine the person registered",
    ),
    (
        "POST",
        "/api/engines/probe-binary",
        "runs a program the caller names",
    ),
    (
        "POST",
        "/api/engines/update-all",
        "updates all engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/install",
        "installs engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/install-recommended",
        "installs engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/native-sessions/delete",
        "deletes a native session stored for the person's engine",
    ),
    (
        "POST",
        "/api/engines/{id}/update",
        "updates engine software",
    ),
    (
        "POST",
        "/api/browser-profiles/{id}/rename",
        "the person renames their own browser profile; only the stored name changes, so a profile open in a tab can be renamed",
    ),
    (
        "POST",
        "/api/keybindings/reset",
        "the person resets one of their own keybindings to its built-in default",
    ),
    (
        "POST",
        "/api/policy/rules",
        "adds a rule that can auto-allow an engine's tool calls",
    ),
    (
        "DELETE",
        "/api/policy/rules/{id}",
        "removes a rule the person set; changes what is allowed or asked",
    ),
    (
        "PUT",
        "/api/preferences",
        "changes preferences that can set permission defaults",
    ),
    (
        "PUT",
        "/api/projects/{id}/preferences",
        "changes a project's preferences",
    ),
    (
        "GET",
        "/api/projects/{id}/forge-access",
        "probes the repository with the person's active forge account",
    ),
    (
        "PUT",
        "/api/projects/{id}/forge-access",
        "changes which forge handles this checkout's origin",
    ),
    (
        "POST",
        "/api/projects/{id}/git/init",
        "turns the person's folder into a repository (writes .git in it)",
    ),
    (
        "POST",
        "/api/projects/{id}/issue-tracker",
        "the person chooses the tracker and scope the project's issues come from",
    ),
    (
        "POST",
        "/api/projects/{id}/publish",
        "publishes the project to the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/close",
        "closes pull requests on the forge as the person",
    ),
    (
        "PATCH",
        "/api/projects/{id}/pulls/{number}",
        "edits a pull request on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/action",
        "closes, reopens, reverts or deletes the branch of a pull request as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/comments",
        "posts a comment on the forge as the person",
    ),
    (
        "PATCH",
        "/api/projects/{id}/pulls/{number}/comments/{comment}",
        "edits the person's comment on the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/comments/{comment}/react",
        "reacts on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/labels",
        "changes a pull request's labels on the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/reviewers",
        "requests or removes reviewers on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/stack",
        "merges or updates a stack of pull requests as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/threads/{thread}/resolve",
        "resolves a review thread on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/merge",
        "merges a pull request as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/checks/rerun",
        "re-runs failed jobs of a check on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/review",
        "submits a review, which can approve, as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/viewed",
        "marks a file viewed or unviewed on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/work-items",
        "links or unlinks an Azure Boards work item on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/trust",
        "grants a project's own settings and scripts authority to run",
    ),
    (
        "POST",
        "/api/projects/{id}/workflows/{run}/approve",
        "approves a workflow run on the forge",
    ),
    (
        "DELETE",
        "/api/projects/{id}/worktrees/{worktree}",
        "removes a worktree and every file in it",
    ),
    (
        "POST",
        "/api/projects/{id}/worktrees/{worktree}/file-actions",
        "explorer writes to the person's files",
    ),
    (
        "POST",
        "/api/questions/{id}/answer",
        "the person's answer to an agent's question",
    ),
    (
        "POST",
        "/api/questions/{id}/dismiss",
        "the person's dismissal of an agent's question",
    ),
    (
        "PUT",
        "/api/settings/engine-credentials/{engine}",
        "turns keeping an engine's API key in the keychain off or on",
    ),
    (
        "PUT",
        "/api/settings/engine-credentials/{engine}/key",
        "saves or replaces an engine's API key in the keychain",
    ),
    (
        "POST",
        "/api/settings/engine-credentials/{engine}/retry",
        "asks the keychain again for an engine's API key state",
    ),
    (
        "DELETE",
        "/api/settings/engine-credentials/{engine}/key",
        "removes an engine's API key from the keychain",
    ),
    (
        "PUT",
        "/api/settings/preferences",
        "changes scoped preferences",
    ),
    (
        "POST",
        "/api/settings/reset-app",
        "Erases all local Orbyn app data and resets the database; only the person may run a full app reset.",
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
