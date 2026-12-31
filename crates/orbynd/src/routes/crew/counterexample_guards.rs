/// Guards for the state-changing Counterexamples routes (merged into [`super::guards::guards`]).
pub static GUARDS: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios",
        "core crew_counterexample_create: Preview, person transport, trusted project, allowlisted declarative scenario only, audited before mutation; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/retention",
        "core crew_counterexample_retention: Preview, person transport, trusted project, trims only oldest terminal rows to explicit per-list caps, dry-run writes nothing, audited per removed row; local only",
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
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}",
        "core crew_counterexample_delete_scenario: Preview, person transport, trusted project, removes a scenario family with no active finding and audits it; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/runs/{run}/cancel",
        "core crew_counterexample_cancel: Preview, person transport, cancels only a live run and signals its runner, never turns a late result into a pass; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/runs/{run}",
        "core crew_counterexample_delete_run: Preview, person transport, trusted project, removes one finished run with no finding and audits it; local only",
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
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}",
        "core crew_counterexample_delete_finding: Preview, person transport, trusted project, removes one terminal finding and audits it; local only",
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
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/cancel",
        "core crew_counterexample_cancel_comparison: Preview, person transport, cancels only a live comparison and signals its runner tree, marks it inconclusive and never lets a late result overwrite it; local only",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}",
        "core crew_counterexample_delete_comparison: Preview, person transport, trusted project, removes one settled comparison not bound to Reality and audits it; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/immunity/rules/{rule_id}/decide",
        "core crew_immunity_decide_rule: Preview, person transport, trusted project, enforces person-owned Bug Immunity rule transitions without auto-promoting provisional runs; local only",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/immunity/evaluate",
        "core crew_immunity_evaluate: Preview, person transport, trusted project, runs bounded Bug Immunity evaluation with cancellation and records evidence without auto-promoting provisional runs; local only",
    ),
];
