pub const ROWS: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/devices/{id}/restart",
        "shuts a local simulator down and boots it again from the person's click; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/shutdown",
        "shuts a local device down from the person's click; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/code-runs/{id}/cancel",
        "the person stops a live Code Mode run and denies the approval it waits on; no engine or worker stops another's work (docs/code-mode.md)",
    ),
    (
        "POST",
        "/api/threads/{id}/pulls/{number}/step-watch",
        "the person selects a repository, pull request and optional plan step to monitor",
    ),
    (
        "DELETE",
        "/api/threads/{id}/pulls/{number}/step-watch",
        "the person stops their monitoring",
    ),
    (
        "POST",
        "/api/threads/{id}/pulls/{number}/step-watch/review",
        "the person asks to review a fresh failure before a Crew handoff",
    ),
    (
        "POST",
        "/api/threads/{id}/session-plan",
        "the person chooses which saved plan will inform future turns in this thread",
    ),
    (
        "POST",
        "/api/threads/{id}/session-plan/continue",
        "only a person may copy a saved checkpoint into a new linked Solo thread",
    ),
    (
        "POST",
        "/api/memory",
        "the person saves a new memory entry on this device",
    ),
    (
        "PATCH",
        "/api/memory/{id}",
        "the person edits a saved memory entry",
    ),
    (
        "POST",
        "/api/memory/{id}/approve",
        "the person approves a pending memory suggestion",
    ),
    (
        "DELETE",
        "/api/memory/{id}",
        "the person forgets a memory or discards a pending suggestion",
    ),
    (
        "POST",
        "/api/memory/{id}/restore",
        "the person restores a forgotten memory within its 10-second Undo window",
    ),
    (
        "POST",
        "/api/tools/inspect-artifact",
        "reads bounded header metadata from one local file selected by the person",
    ),
    (
        "POST",
        "/api/projects/{id}/security-reviews/preview",
        "builds the exact redacted preview and snapshot digest for the person's selected files before a private security review",
    ),
    (
        "GET",
        "/api/projects/{id}/security-reviews",
        "lists owner-only private security review reports for a trusted project",
    ),
    (
        "POST",
        "/api/projects/{id}/security-reviews",
        "runs an explicitly confirmed private security review over selected redacted files and stores the owner-only report",
    ),
    (
        "GET",
        "/api/projects/{id}/security-reviews/{report_id}",
        "reads one owner-only private security review report and its findings",
    ),
    (
        "DELETE",
        "/api/projects/{id}/security-reviews/{report_id}",
        "permanently deletes an owner-only private security review report and its findings from local storage",
    ),
    (
        "PATCH",
        "/api/projects/{id}/security-reviews/{report_id}/findings/{finding_id}",
        "updates the owner's local disposition on one private security review finding",
    ),
];
