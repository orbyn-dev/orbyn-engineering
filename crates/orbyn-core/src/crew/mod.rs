//! Crew (Preview): the engine-agnostic crew of agents, behind `CoreConfig::crew_preview`.
//! This group holds the router, the task lifecycle, the verifier, the bus and the tools; the protocol's objects are in
//! `orbyn-contracts` and their tables in `store`.

mod accessibility;
pub mod always_on;
mod artifact_retention;
mod autopilot;
mod background;
mod background_daily;
mod background_listeners;
mod background_start;
pub mod backtest;
pub mod bot_drain;
pub mod briefing;
mod browser;
mod budget;
mod bus;
mod cancel;
pub(crate) mod capacity;
pub mod changes;
mod channel_api;
pub mod channel_router;
pub(crate) mod channel_runner;
pub(crate) mod channel_wake;
mod checks;
mod classes;
mod close_lead;
mod codex_homes;
pub mod continuity;
mod dashboard;
pub mod decisions;
#[cfg(debug_assertions)]
pub mod dev_seed;
#[cfg(debug_assertions)]
pub mod dev_seed_merges;
mod draft;
pub mod escapes;
mod evidence_files;
mod filters;
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
mod flow;
pub mod futures;
mod gather;
pub(crate) mod goal;
pub(crate) mod goal_delivery;
mod guard;
mod http_probe;
mod index_flags;
mod leases;
pub mod lessons;
mod lessons_person;
pub mod lessons_view;
mod licence;
pub(crate) mod lifecycle;
pub mod maintenance;
mod needs_you;
pub mod oracle;
mod page_detail;
mod persist;
mod person_check;
mod person_start;
mod preview;
pub mod profile;
pub mod proposals;
mod protect;
mod prove_head;
pub mod reality;
mod recover;
mod report;
pub mod rerun;
mod resume;
mod retry_start;
mod review;
mod router;
pub mod routines;
mod score;
mod settle;
mod stamp;
mod start;
mod stop;
mod task_checks;
mod task_ledger;
mod thread_gate;
mod tier_settings;
mod tiers;
mod tool;
pub mod triggers;
mod verify;
mod view;
mod visual;
mod watch;
pub(crate) mod worker_process;
mod workers;
mod working;
pub mod workspaces;
mod worktree;

#[cfg(test)]
mod tests;

pub(crate) use flow::scrub::Scrub;
pub(crate) use workers::worker_refusal;

pub use artifact_retention::DEFAULT_ARTIFACT_RETENTION_DAYS;
pub(crate) use autopilot::GateReview;
pub use autopilot::{
    APPROVAL_LIFETIME_SECS, Answer, Answering, Approver, Approvers, Autopilot, COMMENT_MAX,
    DIGEST_HOURS_MAX, DiffFacts, Grants, HELD_LIFETIME_SECS, IN_A_ROW, IN_A_RUN, MERGE_TOOLS,
    MergeOperation, MergeOutcome, MergeRequest, MergeTarget, Mode, ModeScope, Need, OFFSET_MAX,
    Outcome, PAGE_DEFAULT, PAGE_MAX, Page, RULES, Rate, RecentTotals, Refusal, ReviewAnswer,
    ReviewItem, ReviewQueue, Risk, SHOWN_MAX, Scene, Scored, Summary, WatchOutcome, area_of,
    areas_of, check_words, injection_in, lane_ran, owed_lanes, refuse, review_window, score,
    sensitive, tier_of, valid_id,
};
pub use background::{
    BackgroundEnd, EVERY_HOURS_MAX, MINUTES_MAX, NAME_MAX, SETTING_MAX, TURNS_MAX,
    WATCH_COMMAND_MAX,
};
pub use browser::{
    BrowserHost, HostFailure, PageMetrics, PageReport, PageRequest, ShellBrowserHost, VIEWPORT,
};
pub use bus::{ASK_TOOL, BOARD_READ_TOOL, BOARD_WRITE_TOOL, BUS_TOOLS, Bus, Limits, POST_TOOL};
pub use classes::{
    BUILT_IN as CLASS_BUILT_IN, ClassFile, Glob, PathClasses, base_commit, classify,
    classify_paths, read_class_file,
};
pub use gather::{LeftOut, Machine};
pub use guard::{find_secret, key_needles, redact, refuse_leak, refuse_secret, withhold};
pub(crate) use leases::LeaseGuard;
pub use leases::{LEASE_RELEASE_TOOL, LEASE_REQUEST_TOOL, LEASE_TOOLS, refuse_protected};
pub use needs_you::WORKER_STOPPED_TWICE;
pub use protect::protected_changes;
pub use review::{
    CHECK_FINDING_TOOL, CODE_LANE, FINDING_TOOL, FindingStatus, REVIEW_TOOL, REVIEW_TOOLS,
    RULES_FILE, RuleLane, SECURITY_LANE, STATUS_TOOL, agrees, fingerprint, read_rules, status_of,
};
pub use router::{RouteFailure, RouteInput, RouteRefusal, route};
pub use score::{EvalHistory, SEED_PASS_PERMILLE};
pub use stamp::Stamper;
pub use tiers::{AcpTierAssignment, RouterConfig, TierWords, WorkerProvider, tier_model};
pub use tool::{
    DELEGATE_TOOL, REPORT_TOOL, RESUME_TOOL, ROUTE_TOOL, START_TOOL, STOP_TOOL, is_tool, tool_specs,
};
pub(crate) use tool::{delegate_tool_spec, tool_specs_for_thread};
pub use verify::Judgement;
pub use view::EngineView;

/// The wire spelling of an enum, such as `code_review`.
pub(crate) fn wire_name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}
