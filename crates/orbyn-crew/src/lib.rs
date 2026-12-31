//! Pure Crew domain modules: state machines, queues, drain, wake, goals,
//! blast/shell safety scanners, routing/scoring/filters, lifecycle/guardrails,
//! and pure check_kinds/counterexamples/futures/backtest/capacity/oracle helpers.

pub mod autopilot;
pub mod background;
pub mod backtest;
pub mod bot_drain;
pub mod bus;
pub mod capacity;
pub mod channel_router;
pub mod channel_wake;
pub mod check_kinds;
pub mod checks;
pub mod complexity;
pub mod counterexamples;
pub mod escapes;
pub mod flow;
pub mod futures;
pub mod goal;
pub mod intent_debugger;
pub mod maintenance;
pub mod oracle;
pub mod review;
pub mod routing;
pub mod task_lifecycle;
pub mod time_machine;
pub mod workspace;

pub use orbyn_redaction::{find_secret, key_needles, redact, refuse_leak, refuse_secret, withhold};
pub use review::SECURITY_LANE;
pub use review::rules::RULES_FILE;

/// Re-exports used by internal modules via `crate::<module>`.
pub use check_kinds::{
    accessibility, browser, budget, http_probe, licence, page_detail, preview, visual,
};
pub use workspace::{artifact_retention, evidence_files, index_flags, protect};

/// The wire spelling of an enum, such as `code_review`.
pub fn wire_name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn fixture_merge_record(
    task: &str,
    repo: &str,
    branch: &str,
    text: &str,
) -> orbyn_store::MergeRecord {
    orbyn_store::MergeRecord {
        id: 0,
        task_id: task.to_owned(),
        crew_id: "crew-1".to_owned(),
        repo: repo.to_owned(),
        branch: branch.to_owned(),
        before_commit: "a".repeat(40),
        merge_commit: "b".repeat(40),
        candidate: "c".repeat(40),
        risk: "high".to_owned(),
        reasons: serde_json::json!(["touches CI", text]),
        areas: vec!["src/app".to_owned()],
        engine: "claude".to_owned(),
        mode: "full".to_owned(),
        files: 3,
        lines: 30,
        proof: serde_json::json!({ "cost": null, "task_checks": [], "note": text }),
        not_verified: serde_json::json!([text]),
        merged_unix: orbyn_util::util::unix_now(),
        due_unix: None,
        review_state: "waiting".to_owned(),
        comment: None,
        watch: "unknown".to_owned(),
        reverted_commit: None,
        reverted_reason: None,
        needs_person: None,
    }
}
