//! Crew autonomy and safety `Person` rows: capacity and oracle settings, approvals,
//! autopilot, background crews, backtests, escapes, lessons, skill proposals and the guard targets.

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
];
