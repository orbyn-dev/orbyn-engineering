//! Crew (Preview): the engine-agnostic crew of agents, behind `CoreConfig::crew_preview`.
//! This group holds the router, the task lifecycle, the verifier, the bus and the tools; the protocol's objects are in
//! `orbyn-contracts` and their tables in `store`.

pub mod always_on;
mod autopilot;
mod background;
pub mod backtest;
pub use orbyn_crew::bot_drain;
pub mod briefing;
mod bus;
pub(crate) mod capacity;
pub mod channel_router;
pub(crate) mod channel_runner;
pub(crate) use orbyn_crew::channel_wake;
mod check_kinds;
mod classes;
pub mod continuity;
pub mod counterexamples;
pub mod decisions;
mod deliverables;
mod dispatch_intent;
pub mod escapes;
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
pub(crate) mod flow;
pub mod futures;
pub(crate) mod goal;
pub(crate) mod goal_delivery;
pub mod history_boundary;
pub mod maintenance;
mod ops;
pub(crate) mod policy_read;

pub(crate) use ops::channel_api::settle_after_restart;
pub mod oracle;
pub mod profile;
pub mod reality;
pub mod rerun;
mod review;
pub mod routines;
mod routing;
pub(crate) mod scope_hints;
mod session_view;
pub(crate) mod skill_inventory;
pub mod skills;
pub(crate) mod stall;
mod start;
mod task_lifecycle;
mod tool_groups;
mod verification;
pub(crate) mod workflows;
mod workspace;
pub mod workspaces;

pub use background::triggers;
#[allow(unused_imports)]
pub(in crate::crew) use background::{
    daily as background_daily, listeners as background_listeners, start as background_start, watch,
};
#[allow(unused_imports)]
pub(in crate::crew) use check_kinds::{
    accessibility, browser, budget, http_probe, licence, page_detail, preview, visual,
};
pub use ops::changes;
#[allow(unused_imports)]
pub(in crate::crew) use ops::{
    channel_api, dashboard, lessons_person, needs_you, task_ledger, tool,
};
#[cfg(debug_assertions)]
pub use ops::{dev_seed, dev_seed_merges};
pub use ops::{lessons, lessons_view, proposals, rollback_rehearsal};
pub(crate) use routing::worker_process;
#[allow(unused_imports)]
pub(in crate::crew) use routing::{
    filters, gather, router, score, tier_settings, tiers, view, workers, working,
};
pub(crate) use task_lifecycle::lifecycle;
#[allow(unused_imports)]
pub(in crate::crew) use task_lifecycle::{
    cancel, close_lead, draft, persist, person_start, recover, report, resume, retry_start, stamp,
    stop,
};
#[allow(unused_imports)]
pub(in crate::crew) use verification::{
    checks, person_check, prove_head, settle, task_checks, thread_gate, verify,
};
#[allow(unused_imports)]
pub(in crate::crew) use workspace::{
    artifact_retention, codex_homes, evidence_files, guard, index_flags, leases, protect, worktree,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use session_view::delegated::context::{
    SHOWN_EVENT as DELEGATED_WORK_SHOWN_EVENT, SOURCE_KIND as DELEGATED_WORK_SOURCE_KIND,
};
pub(crate) use session_view::delegated::source_record as delegated_work_source_record;
pub(crate) use session_view::{MONITORING_EVENT, MONITORING_SOURCE, NO_SIDE_EFFECTS_NOTE};
pub(crate) mod plan_restore;
pub(crate) use workers::worker_refusal;

pub use crate::redaction::{
    find_secret, key_needles, redact, refuse_leak, refuse_secret, withhold,
};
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
pub use capacity::{
    CapacityDecision, CapacityLedgerSnapshot, CapacityReservation, CapacityReservationRequest,
    CapacityResource, CapacitySettlement, CapacitySettlementError, CapacitySettlementReceipt,
    CommittedUsage, OperatingWindowBudget, OperatingWindowLedger, ReservedUsage, WindowOverride,
};
pub use classes::{
    BUILT_IN as CLASS_BUILT_IN, ClassFile, Glob, PathClasses, base_commit, classify,
    classify_paths, read_class_file,
};
pub use gather::{LeftOut, Machine};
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
    CONTEXT_CANDIDATES_TOOL, DELEGATE_TOOL, REPORT_TOOL, RESTORE_CONTEXT_TOOL, RESTORE_PLAN_TOOL,
    RESUME_TOOL, ROUTE_TOOL, START_TOOL, STOP_TOOL, TELL_USER_TOOL, is_tool, tool_specs,
};
pub(crate) use tool::{delegate_tool_spec, tool_specs_for_thread};
pub use verify::Judgement;
pub use view::EngineView;
pub use workflows::change_proposals::{
    AppliedChangeReceipt, ChangeProposalState, DEFAULT_POLICY_HARD_MAX_COMPUTERS,
    DEFAULT_POLICY_HARD_MAX_COST_MICROS, DEFAULT_POLICY_HARD_MAX_WORKERS, ProposalSourceOrigin,
    UndoneChangeReceipt, WorkflowChangeConfigSnapshot, WorkflowChangeError,
    WorkflowChangeFieldDiff, WorkflowChangePatch, WorkflowChangePolicy, WorkflowChangeProposal,
    WorkflowChangeProposalRequest, parse_conversational_workflow_request,
};

/// The wire spelling of an enum, such as `code_review`.
pub(crate) fn wire_name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}
