//! Which Crew routes change state, so Autopilot's always-denied list can refuse them by path whatever the mode, as it does the
//! account's (`account::changes`). An agent reaches the service as a network action or a command, not through a handler, so the
//! marker is this list, and `orbynd`'s route-table test fails when a route under `/api/crew` is in neither list.
//!
//! The check is by path and ignores the method: any path under `/api/crew/` that is not a listed read counts as a change, so a
//! route nobody listed is refused until someone says it is a read. Spelling tricks (case, `//`, `.`/`..`, a query or trailing
//! slash, percent-encoded letters) do not hide a path.

use crate::account::changes::{normalize, paths_with_prefix, pattern_matches};

/// Every route under `/api/crew` that changes state, as `(method, path)`. A `{id}` segment matches any one segment.
pub const STATE_CHANGING: &[(&str, &str)] = &[
    ("POST", "/api/crew/flow/tasks/{id}/artifacts/prune"),
    ("POST", "/api/crew/tasks/{id}/merge"),
    ("POST", "/api/crew/backtest/settings"),
    ("POST", "/api/crew/backtest/start"),
    ("POST", "/api/crew/backtest/{id}/stop"),
    ("POST", "/api/crew/settings/engine-tiers/save"),
    ("POST", "/api/crew/capacity/settings"),
    ("POST", "/api/crew/capacity/tasks/{id}"),
    ("POST", "/api/crew/projects/{id}/window-capacity/pause"),
    ("POST", "/api/crew/flow/tasks/{id}/lanes"),
    ("POST", "/api/crew/flow/tasks/{id}/lanes/cancel"),
    ("POST", "/api/crew/oracle/settings"),
    ("POST", "/api/crew/oracle/tasks/{id}/run"),
    ("POST", "/api/crew/review/{id}/consent"),
    ("POST", "/api/crew/review/{id}/remove-lane"),
    ("POST", "/api/crew/flow/findings/{id}/dismiss"),
    ("POST", "/api/crew/flow/messages/send"),
    ("PUT", "/api/crew/autopilot/mode"),
    ("POST", "/api/crew/autopilot/digest/schedule/set"),
    ("POST", "/api/crew/autopilot/confirm"),
    ("POST", "/api/crew/autopilot/areas/override"),
    ("POST", "/api/crew/autopilot/areas/follow"),
    ("POST", "/api/crew/autopilot/merge-queue/{id}/resolve"),
    ("POST", "/api/crew/autopilot/review/{id}/looks-good"),
    ("POST", "/api/crew/autopilot/review/{id}/comment"),
    // A read in a POST (the comment is in the body): marked so an agent cannot ask it, and local only.
    ("POST", "/api/crew/autopilot/review/{id}/comment-preview"),
    // Verification of a run's signed proof: read-only check in a POST, marked so an agent cannot call it and local only.
    ("POST", "/api/crew/flow/runs/{id}/verify"),
    ("POST", "/api/crew/autopilot/review/{id}/revert"),
    ("POST", "/api/crew/approvals/{id}/approve-once"),
    ("POST", "/api/crew/approvals/{id}/deny"),
    ("POST", "/api/crew/approvals/{id}/dismiss"),
    ("POST", "/api/crew/approvals/second-engine/{id}/dismiss"),
    ("POST", "/api/crew/background/create"),
    ("POST", "/api/crew/background/{id}/update"),
    ("POST", "/api/crew/background/{id}/enable"),
    ("POST", "/api/crew/background/{id}/disable"),
    ("POST", "/api/crew/background/{id}/delete"),
    ("POST", "/api/crew/background/{id}/run-now"),
    ("POST", "/api/crew/background/runs/{id}/acknowledge"),
    ("POST", "/api/crew/tasks"),
    ("POST", "/api/crew/tasks/{id}/checks"),
    ("POST", "/api/crew/tasks/{id}/rerun-checks"),
    ("POST", "/api/crew/tasks/{id}/prove-head"),
    ("POST", "/api/crew/tasks/{id}/checks/{check}/decide"),
    ("POST", "/api/crew/tasks/{id}/cancel"),
    ("POST", "/api/crew/tasks/{id}/retry-elsewhere"),
    ("POST", "/api/crew/tasks/{id}/reassign"),
    ("POST", "/api/crew/needs-you/answer"),
    ("POST", "/api/crew/needs-you/dismiss"),
    ("POST", "/api/crew/needs-you/notify"),
    ("POST", "/api/crew/autopilot/digest/claim"),
    ("POST", "/api/crew/lead/{thread_id}/close"),
    ("POST", "/api/crew/guard/targets/add"),
    ("POST", "/api/crew/guard/targets/{id}/remove"),
    ("POST", "/api/crew/escapes/mark"),
    ("POST", "/api/crew/escapes/{id}/confirm"),
    ("POST", "/api/crew/escapes/{id}/dismiss"),
    ("POST", "/api/crew/escapes/{id}/gap"),
    ("POST", "/api/crew/escapes/{id}/check"),
    ("POST", "/api/crew/escapes/{id}/check/accept"),
    ("POST", "/api/crew/escapes/{id}/check/retry"),
    ("POST", "/api/crew/escapes/{id}/check/withdraw"),
    ("POST", "/api/crew/escapes/{id}/check/approve"),
    ("POST", "/api/crew/lessons"),
    ("PATCH", "/api/crew/lessons/{id}"),
    ("DELETE", "/api/crew/lessons/{id}"),
    ("POST", "/api/crew/lessons/{id}/disable"),
    ("POST", "/api/crew/lessons/{id}/enable"),
    ("POST", "/api/crew/lessons/{id}/undo"),
    ("POST", "/api/crew/lessons/{id}/promote"),
    ("POST", "/api/crew/lessons/{id}/demote"),
    ("PUT", "/api/crew/lessons/settings"),
    ("POST", "/api/crew/skill-proposals/{id}/approve"),
    ("POST", "/api/crew/skill-proposals/{id}/dismiss"),
    ("POST", "/api/crew/projects/{id}/pinned-ref/confirm"),
    ("POST", "/api/crew/projects/{id}/pinned-ref/reset"),
    ("POST", "/api/crew/projects/{id}/worker-provider/set"),
    ("POST", "/api/crew/profile/apply"),
    ("PUT", "/api/crew/settings"),
    (
        "PUT",
        "/api/crew/settings/default-roster/bots/{bot_id}/selection",
    ),
    (
        "DELETE",
        "/api/crew/settings/default-roster/bots/{bot_id}/selection",
    ),
    ("PUT", "/api/crew/projects/{id}/futures"),
    ("POST", "/api/crew/projects/{id}/futures/preview"),
    ("POST", "/api/crew/projects/{id}/futures/rehearsal"),
    ("POST", "/api/crew/projects/{id}/futures/{experiment}/start"),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/decide",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/cancel",
    ),
    ("DELETE", "/api/crew/projects/{id}/futures/{experiment}"),
    ("POST", "/api/crew/projects/{id}/time-machine/replay"),
    (
        "POST",
        "/api/crew/projects/{id}/always-on/observations/{obs_id}/dismiss",
    ),
    ("POST", "/api/crew/projects/{id}/routines"),
    (
        "POST",
        "/api/crew/projects/{id}/routines/{routine_id}/approve",
    ),
    ("POST", "/api/crew/projects/{id}/routines/{routine_id}/link"),
    ("DELETE", "/api/crew/projects/{id}/routines/{routine_id}"),
    ("POST", "/api/crew/projects/{id}/maintenance/features"),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/features/{feature_id}/watcher",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/maintenance/features/{feature_id}/repair",
    ),
    ("POST", "/api/crew/projects/{id}/maintenance/watcher"),
    ("POST", "/api/crew/projects/{id}/maintenance/design-frames"),
    ("POST", "/api/crew/projects/{id}/continuity/policy"),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/resume",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/abandon",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/continuity/holds/{hold_id}",
    ),
    ("POST", "/api/crew/projects/{id}/counterexamples/scenarios"),
    ("POST", "/api/crew/projects/{id}/counterexamples/retention"),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/revise",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/accept",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/retire",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/run",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/runs/{run}/cancel",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/runs/{run}",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/assign",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/verify",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/dismiss",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/decide",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/cancel",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/immunity/rules/{rule_id}/decide",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/immunity/evaluate",
    ),
    ("POST", "/api/crew/projects/{id}/decisions"),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/supersede",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/evidence",
    ),
    // Read-only intent analysis in a POST: marked so an agent cannot call it and local only.
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/intent-debug",
    ),
    ("DELETE", "/api/crew/projects/{id}/decisions/{decision_id}"),
    ("POST", "/api/crew/projects/{id}/reality"),
    ("POST", "/api/crew/projects/{id}/reality/{run_id}/bind"),
    ("POST", "/api/crew/projects/{id}/reality/{run_id}/import"),
    ("POST", "/api/crew/projects/{id}/reality/{run_id}/cancel"),
    ("POST", "/api/crew/projects/{id}/rule-proposals"),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/approve",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/reject",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/disable",
    ),
    ("POST", "/api/crew/projects/{id}/workspaces/grants"),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/grants/{grant_id}",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover/heartbeat",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/workspaces/{workspace_id}",
    ),
    ("DELETE", "/api/crew/projects/{id}/workflows/{workflow_id}"),
    ("POST", "/api/crew/projects/{id}/workflow-changes/preview"),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/apply",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/reject",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/workflow-changes/{proposal_id}/undo",
    ),
    ("PUT", "/api/crew/projects/{id}/profile"),
    ("DELETE", "/api/crew/projects/{id}/profile"),
    (
        "PUT",
        "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
    ),
    (
        "DELETE",
        "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
    ),
    ("POST", "/api/crew/projects/{id}/profile/probe"),
    ("POST", "/api/crew/threads/{id}/channel/post"),
    ("POST", "/api/crew/threads/{id}/bots/{bot_id}/messages"),
    (
        "PATCH",
        "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}",
    ),
    (
        "DELETE",
        "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}",
    ),
    ("POST", "/api/crew/threads/{id}/bots/{bot_id}/stop"),
    ("POST", "/api/crew/threads/{id}/session/deliverables"),
    ("POST", "/api/crew/threads/{id}/session/deliverables/remove"),
    ("POST", "/api/crew/threads/{id}/session/restore/cancel"),
    ("POST", "/api/crew/threads/{id}/session/restore/select"),
    ("POST", "/api/crew/threads/{id}/goal"),
    ("POST", "/api/crew/threads/{id}/goal/start"),
    ("POST", "/api/crew/threads/{id}/stop-all"),
    ("PUT", "/api/crew/threads/{id}/comms-mode"),
];

/// Reads confer no action authority. The notice projection may record observed
/// second-engine availability, never approve or retry work.
pub const READS: &[(&str, &str)] = &[
    ("GET", "/api/crew/settings/engine-tiers"),
    ("GET", "/api/crew/review/{id}/controls"),
    ("GET", "/api/crew/backtest/estimate"),
    ("GET", "/api/crew/backtest/settings"),
    ("GET", "/api/crew/backtest/start-view"),
    ("GET", "/api/crew/backtest/{id}/report"),
    ("GET", "/api/crew/capacity"),
    ("GET", "/api/crew/capacity/coverage"),
    ("GET", "/api/crew/capacity/coverage/area"),
    ("GET", "/api/crew/projects/{id}/window-capacity"),
    ("GET", "/api/crew/platform-qualification"),
    ("GET", "/api/crew/preview"),
    ("GET", "/api/crew/autopilot"),
    ("GET", "/api/crew/autopilot/guards"),
    ("GET", "/api/crew/autopilot/risk/{id}"),
    ("GET", "/api/crew/autopilot/review"),
    ("GET", "/api/crew/autopilot/review/{id}/revert-check"),
    ("GET", "/api/crew/autopilot/merge-queue"),
    ("GET", "/api/crew/autopilot/watch"),
    ("GET", "/api/crew/autopilot/digest"),
    ("GET", "/api/crew/autopilot/digest/schedule"),
    ("GET", "/api/crew/autopilot/areas"),
    ("GET", "/api/crew/autopilot/areas/history"),
    ("GET", "/api/crew/autopilot/thresholds"),
    ("GET", "/api/crew/approvals"),
    ("GET", "/api/crew/approvals/held"),
    ("GET", "/api/crew/approvals/second-engine"),
    ("GET", "/api/crew/stops"),
    ("GET", "/api/crew/trust"),
    ("GET", "/api/crew/background"),
    ("GET", "/api/crew/background/runs/{run_id}"),
    ("GET", "/api/crew/background/{id}"),
    ("GET", "/api/crew/background/{id}/runs"),
    ("GET", "/api/crew/background/{id}/watch"),
    ("GET", "/api/crew/background/{id}/watch/changes"),
    ("GET", "/api/crew/guard/targets"),
    ("GET", "/api/crew/guard/test"),
    ("GET", "/api/crew/classes"),
    ("GET", "/api/crew/classes/test"),
    ("GET", "/api/crew/dashboard"),
    ("GET", "/api/crew/dashboard/projects"),
    ("GET", "/api/crew/projects/{id}/pinned-ref"),
    ("GET", "/api/crew/projects/{id}/worker-provider"),
    ("GET", "/api/crew/route/{id}"),
    ("GET", "/api/crew/escapes"),
    ("GET", "/api/crew/escapes/thresholds"),
    ("GET", "/api/crew/escapes/possible"),
    ("GET", "/api/crew/escapes/counts"),
    ("GET", "/api/crew/escapes/report"),
    ("GET", "/api/crew/escapes/{id}"),
    ("GET", "/api/crew/lessons"),
    ("GET", "/api/crew/lessons/{id}"),
    ("GET", "/api/crew/skill-proposals"),
    ("GET", "/api/crew/flow/board"),
    ("GET", "/api/crew/needs-you"),
    ("GET", "/api/crew/oracle"),
    ("GET", "/api/crew/oracle/report"),
    ("GET", "/api/crew/oracle/tasks/{id}"),
    ("GET", "/api/crew/lead/{thread_id}/live"),
    ("GET", "/api/crew/flow/crews"),
    ("GET", "/api/crew/flow/facts"),
    ("GET", "/api/crew/flow/map"),
    ("GET", "/api/crew/flow/messages"),
    ("GET", "/api/crew/flow/run-link"),
    ("GET", "/api/crew/flow/tasks"),
    ("GET", "/api/crew/flow/tasks/{id}"),
    ("GET", "/api/crew/flow/tasks/{id}/artifacts"),
    ("GET", "/api/crew/flow/tasks/{id}/artifacts/diff"),
    ("GET", "/api/crew/flow/tasks/{id}/gates"),
    ("GET", "/api/crew/flow/tasks/{id}/lanes"),
    ("GET", "/api/crew/flow/tasks/{id}/lanes/{lane_id}"),
    ("GET", "/api/crew/flow/tasks/{id}/run"),
    ("GET", "/api/crew/tasks/{id}/ledger"),
    ("GET", "/api/crew/tasks/{id}/samples"),
    ("GET", "/api/crew/settings"),
    (
        "GET",
        "/api/crew/settings/default-roster/bots/{bot_id}/selection",
    ),
    ("GET", "/api/crew/projects/{id}/futures"),
    ("GET", "/api/crew/projects/{id}/futures/{experiment}"),
    ("GET", "/api/crew/projects/{id}/always-on"),
    ("GET", "/api/crew/projects/{id}/briefing"),
    ("GET", "/api/crew/projects/{id}/continuity"),
    ("GET", "/api/crew/projects/{id}/counterexamples"),
    ("GET", "/api/crew/projects/{id}/counterexamples/runs/{run}"),
    (
        "GET",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}",
    ),
    (
        "GET",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}",
    ),
    (
        "GET",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}",
    ),
    ("GET", "/api/crew/projects/{id}/counterexamples/immunity"),
    ("GET", "/api/crew/projects/{id}/decisions"),
    ("GET", "/api/crew/projects/{id}/maintenance"),
    ("GET", "/api/crew/projects/{id}/outcome-digest"),
    ("GET", "/api/crew/projects/{id}/profile"),
    (
        "GET",
        "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
    ),
    ("GET", "/api/crew/projects/{id}/reality"),
    ("GET", "/api/crew/projects/{id}/reality/{run_id}"),
    ("GET", "/api/crew/projects/{id}/rule-proposals"),
    ("GET", "/api/crew/projects/{id}/workspaces"),
    ("GET", "/api/crew/projects/{id}/workflows"),
    ("GET", "/api/crew/projects/{id}/workflow-changes/snapshot"),
    ("POST", "/api/crew/projects/{id}/workflows/dry-run"),
    ("GET", "/api/crew/threads/bots-summary"),
    ("GET", "/api/crew/threads/{id}/bots"),
    ("GET", "/api/crew/threads/{id}/bots/{bot_id}/attachments"),
    ("GET", "/api/crew/threads/{id}/bots/{bot_id}/messages"),
    ("GET", "/api/crew/threads/{id}/channel/stream"),
    ("GET", "/api/crew/threads/{id}/jobs/{job_id}/log"),
    ("GET", "/api/crew/threads/{id}/session"),
    ("GET", "/api/crew/threads/{id}/session/restore/candidates"),
    ("GET", "/api/crew/threads/{id}/tool-groups"),
];

const PREFIX: &str = "/api/crew";

/// True when a request to `path` could change Crew state: it is under `/api/crew` and is not a listed read.
pub fn changes_crew_state(path: &str) -> bool {
    let path = normalize(path);
    if !(path == PREFIX || path.starts_with("/api/crew/")) {
        return false;
    }
    STATE_CHANGING
        .iter()
        .any(|(_, route)| pattern_matches(route, &path))
        || !READS.iter().any(|(_, route)| pattern_matches(route, &path))
}

/// Whether text names a Crew route that changes state.
pub fn crew_change(text: &str) -> bool {
    paths_with_prefix(text, PREFIX)
        .iter()
        .any(|path| changes_crew_state(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The read paths that a state-changing route shares: lessons read and write one path (the list, and one lesson's
    /// edit and delete). The marker is by path and ignores the method, so it refuses the shared path whole: an agent may
    /// not send a person's write, and the read costs the conservative answer.
    fn shared_with_a_change(route: &str) -> bool {
        STATE_CHANGING
            .iter()
            .any(|(_, change)| pattern_matches(change, route))
    }

    #[test]
    fn every_listed_change_is_refused_and_every_read_is_not() {
        for (_, route) in STATE_CHANGING {
            assert!(changes_crew_state(&route.replace("{id}", "t-1")), "{route}");
        }
        for (_, route) in READS {
            // A read that shares its path with a write is refused whole by the path-only marker; the dedicated test
            // below pins that trade and the paths it covers.
            if shared_with_a_change(route) {
                continue;
            }
            assert!(
                !changes_crew_state(&route.replace("{id}", "t-1")),
                "{route}"
            );
        }
    }

    #[test]
    fn a_read_that_shares_a_person_writes_path_is_refused_whole() {
        for path in ["/api/crew/lessons", "/api/crew/lessons/les_one"] {
            assert!(changes_crew_state(path), "{path}");
            assert!(crew_change(&format!("curl {path}")), "{path}");
        }
        assert!(READS.contains(&("GET", "/api/crew/lessons")));
        assert!(READS.contains(&("GET", "/api/crew/lessons/{id}")));
        assert!(STATE_CHANGING.contains(&("POST", "/api/crew/lessons")));
        assert!(STATE_CHANGING.contains(&("PATCH", "/api/crew/lessons/{id}")));
        assert!(STATE_CHANGING.contains(&("DELETE", "/api/crew/lessons/{id}")));
        // The rest of the lesson paths are changes only.
        for path in [
            "/api/crew/lessons/les_one/disable",
            "/api/crew/lessons/les_one/enable",
            "/api/crew/lessons/les_one/undo",
            "/api/crew/lessons/les_one/promote",
            "/api/crew/lessons/les_one/demote",
            "/api/crew/lessons/settings",
        ] {
            assert!(changes_crew_state(path), "{path}");
        }
    }

    #[test]
    fn the_skill_proposal_read_has_no_write_on_its_path_and_is_not_refused() {
        assert!(!changes_crew_state("/api/crew/skill-proposals"));
        assert!(!crew_change(
            "curl http://127.0.0.1:9/api/crew/skill-proposals"
        ));
        assert!(READS.contains(&("GET", "/api/crew/skill-proposals")));
        for path in [
            "/api/crew/skill-proposals/prop_1/approve",
            "/api/crew/skill-proposals/prop_1/dismiss",
        ] {
            assert!(changes_crew_state(path), "{path}");
            assert!(
                crew_change(&format!("curl -X POST http://127.0.0.1:9{path} -d '{{}}'")),
                "{path}"
            );
        }
    }

    #[test]
    fn an_agents_request_to_a_capacity_write_is_refused_by_path_and_the_reads_are_not() {
        for path in [
            "/api/crew/capacity/settings",
            "/api/crew/capacity/tasks/t-1",
            "/api/crew/projects/p-1/window-capacity/pause",
        ] {
            assert!(changes_crew_state(path), "{path}");
            assert!(
                crew_change(&format!("curl -X POST http://127.0.0.1:9{path} -d x")),
                "{path}"
            );
        }
        for path in [
            "/api/crew/capacity",
            "/api/crew/capacity/coverage",
            "/api/crew/capacity/coverage/area",
            "/api/crew/projects/p-1/window-capacity",
            "/api/crew/platform-qualification",
        ] {
            assert!(!changes_crew_state(path), "{path}");
        }
    }

    #[test]
    fn an_unknown_route_under_crew_counts_as_a_change() {
        assert!(changes_crew_state("/api/crew/new-thing"));
        assert!(changes_crew_state("/api/crew/autopilot/review/t/revert/x"));
        assert!(!changes_crew_state("/api/crews"));
        assert!(!changes_crew_state("/api/projects"));
    }

    #[test]
    fn spelling_tricks_do_not_hide_a_route() {
        for path in [
            "/api/CREW/autopilot/mode",
            "/api//crew/autopilot/mode",
            "/api/./crew/autopilot/mode/",
            "/api/x/../crew/autopilot/mode",
            "/api/%63rew/autopilot/mode",
            "/api/crew/autopilot/mode?x=1",
            "/api/crew/autopilot/review/T-1/REVERT/",
            "/api/crew/autopilot/mo%64e",
        ] {
            assert!(changes_crew_state(path), "{path}");
        }
    }

    #[test]
    fn a_route_is_found_in_a_command_whatever_the_host() {
        assert!(crew_change(
            "curl -X PUT http://127.0.0.1:9/api/crew/autopilot/mode -d '{}'"
        ));
        assert!(!crew_change("curl http://127.0.0.1:9/api/crew/approvals"));
        assert!(!crew_change("ls src"));
    }
}
