//! Crew runtime `Person` rows: flow reviews and lanes, tasks, needs-you, profile apply,
//! always-on, workspaces, reality, routines and maintenance.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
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
        "POST",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover/heartbeat",
        "Crew Workspaces: person key, local only, Preview, renew the dead-man's-switch lease of an active human browser takeover",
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
        "/api/crew/projects/{id}/reality/{run_id}/bind",
        "Crew Reality: person key, local only, Preview, bind a settled Counterexamples comparison to a proposed reality run",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality/{run_id}/complexity",
        "Crew Reality: person key, local only, Preview, evaluate read-only complexity reduction candidates for a reality run",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/reality/{run_id}/import",
        "Crew Reality: person key, local only, Preview, verify independent gates and import bound comparison measurements",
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
        "POST",
        "/api/crew/projects/{id}/routines/{routine_id}/approve",
        "Crew Routines: person key, local only, Preview, approve and execute a paused conditional routine receipt",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/routines/{routine_id}/link",
        "Crew Routines: person key, local only, Preview, link a conditional routine to its next step with cycle rejection",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/routines/{routine_id}",
        "Crew Routines: person key, local only, Preview, delete a conditional routine chain",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workflows/{workflow_id}",
        "Crew Workflows: person key, local only, Preview, delete one saved reusable workflow from the project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/preview",
        "Crew Workflow Changes: person key, local only, Preview, parse and stage a pending conversational workflow change proposal without mutating live settings",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/apply",
        "Crew Workflow Changes: person key, local only, Preview, apply a pending workflow change proposal after optimistic revision and policy checks",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/reject",
        "Crew Workflow Changes: person key, local only, Preview, reject a pending workflow change proposal without mutating live settings",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/undo",
        "Crew Workflow Changes: person key, local only, Preview, revert an applied workflow change proposal as a new monotonic revision using its undo_token",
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
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/features/{feature_id}/repair",
        "Crew Maintenance: person key, local only, Preview, request a bounded repair proposal for a watched feature",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/watcher",
        "Crew Maintenance: person key, local only, Preview, pause or resume every feature watcher atomically",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/design-frames",
        "Crew Maintenance: person key, local only, Preview, report changed design frames that mark bound features at risk and route DesignChange routines",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/maintenance/policy",
        "Crew Maintenance: person key, local only, Preview, configure autonomous engineering maintenance policy",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/pause",
        "Crew Maintenance: person key, local only, Preview, emergency pause or resume autonomous maintenance and cancel active jobs",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/revoke",
        "Crew Maintenance: person key, local only, Preview, revoke autonomous maintenance authorization and cancel active jobs",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/trigger",
        "Crew Maintenance: person key, local only, Preview, evaluate and dispatch a bounded autonomous maintenance trigger",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/time-machine/replay",
        "Crew Time Machine: person key, local only, Preview, replay alternative history in a disposable clone without mutating source",
    ),
];
