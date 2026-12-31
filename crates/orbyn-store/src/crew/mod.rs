//! Crew store modules grouped by topic under `store/crew/`.

use super::{
    AuditRecord, Store, audit_row, delete_thread_in, ensure_live, insert_audit, insert_event,
    new_id, now, parse_wire, project_row, runs, session_plan, session_plan_prerequisites,
    wire_name,
};
#[cfg(test)]
use super::{CoreError, NewProject, NewThread, Result, migrations};

#[allow(
    clippy::module_inception,
    reason = "preserves super::crew::* paths for moved crew submodules"
)]
#[path = "core/crew.rs"]
pub(super) mod crew;
#[path = "core/crew_bus.rs"]
mod crew_bus;
#[cfg(test)]
#[path = "core/crew_bus_tests.rs"]
mod crew_bus_tests;
#[path = "core/crew_chief_comms.rs"]
mod crew_chief_comms;
#[path = "core/crew_dispatch_intents.rs"]
mod crew_dispatch_intents;
#[path = "core/crew_flow.rs"]
mod crew_flow;
#[path = "core/crew_flow_batch.rs"]
mod crew_flow_batch;
#[cfg(test)]
#[path = "core/crew_formats_tests.rs"]
mod crew_formats_tests;
#[cfg(test)]
#[path = "core/crew_lease_tests.rs"]
mod crew_lease_tests;
#[path = "core/crew_leases.rs"]
mod crew_leases;
#[path = "core/crew_profile.rs"]
mod crew_profile;
#[path = "core/crew_run_signatures.rs"]
mod crew_run_signatures;
#[path = "core/crew_runs.rs"]
mod crew_runs;
#[path = "core/crew_schema.rs"]
pub(super) mod crew_schema;
#[path = "core/crew_selection.rs"]
pub(crate) mod crew_selection;
#[cfg(test)]
#[path = "core/crew_tests/mod.rs"]
mod crew_tests;
#[path = "core/profile/thread_modes.rs"]
mod crew_thread_modes;

#[path = "lifecycle/crew_artifact_prunes.rs"]
mod crew_artifact_prunes;
#[path = "lifecycle/crew_cancel.rs"]
mod crew_cancel;
#[path = "lifecycle/crew_guard.rs"]
mod crew_guard;
#[path = "lifecycle/crew_needs_you.rs"]
mod crew_needs_you;
#[path = "lifecycle/crew_paused_starts.rs"]
mod crew_paused_starts;
#[cfg(test)]
#[path = "lifecycle/crew_paused_starts_tests.rs"]
mod crew_paused_starts_tests;
#[path = "lifecycle/crew_rerun.rs"]
mod crew_rerun;
#[path = "lifecycle/crew_resume.rs"]
mod crew_resume;
#[path = "lifecycle/crew_task_checks.rs"]
mod crew_task_checks;
#[path = "lifecycle/crew_task_ledger.rs"]
mod crew_task_ledger;
#[path = "lifecycle/crew_tier_settings.rs"]
mod crew_tier_settings;
#[path = "lifecycle/crew_worker_provider.rs"]
mod crew_worker_provider;

#[cfg(test)]
pub(crate) mod test_fixtures;

#[path = "background/crew_autonomy.rs"]
mod crew_autonomy;
#[path = "background/crew_autonomy_person.rs"]
mod crew_autonomy_person;
#[cfg(test)]
#[path = "background/crew_autonomy_tests.rs"]
mod crew_autonomy_tests;
#[path = "background/crew_autopilot.rs"]
mod crew_autopilot;
#[path = "background/crew_background/mod.rs"]
mod crew_background;
#[path = "background/crew_background_watch.rs"]
mod crew_background_watch;
#[cfg(test)]
#[path = "background/crew_background_watch_tests.rs"]
mod crew_background_watch_tests;
#[path = "background/crew_capacity.rs"]
mod crew_capacity;
#[path = "background/crew_digest_claims.rs"]
mod crew_digest_claims;

#[path = "escapes/crew_escape_checks.rs"]
mod crew_escape_checks;
#[cfg(test)]
#[path = "escapes/crew_escape_checks_tests/mod.rs"]
mod crew_escape_checks_tests;
#[path = "escapes/crew_escape_person.rs"]
mod crew_escape_person;
#[cfg(test)]
#[path = "escapes/crew_escape_person_tests.rs"]
mod crew_escape_person_tests;
#[path = "escapes/crew_escape_retention.rs"]
pub(super) mod crew_escape_retention;
#[path = "escapes/crew_escape_scan.rs"]
mod crew_escape_scan;
#[cfg(test)]
#[path = "escapes/crew_escape_scan_tests.rs"]
mod crew_escape_scan_tests;
#[path = "escapes/crew_escapes.rs"]
mod crew_escapes;
#[cfg(test)]
#[path = "escapes/crew_escapes_tests.rs"]
pub(super) mod crew_escapes_tests;

#[path = "merges/crew_head_proofs.rs"]
mod crew_head_proofs;
#[path = "merges/crew_merge_corrections.rs"]
mod crew_merge_corrections;
#[path = "merges/crew_merge_forge.rs"]
pub(super) mod crew_merge_forge;
#[path = "merges/crew_merges.rs"]
mod crew_merges;
#[cfg(test)]
#[path = "merges/crew_merges_tests.rs"]
mod crew_merges_tests;
#[path = "merges/crew_person_commits.rs"]
mod crew_person_commits;
#[path = "merges/crew_provenance.rs"]
mod crew_provenance;
#[path = "merges/crew_solo_merges.rs"]
mod crew_solo_merges;
#[cfg(test)]
#[path = "merges/crew_solo_merges_tests.rs"]
mod crew_solo_merges_tests;

#[path = "review/crew_finding_dismissals.rs"]
mod crew_finding_dismissals;
#[path = "review/crew_manual_checks.rs"]
mod crew_manual_checks;
#[cfg(test)]
#[path = "review/crew_manual_checks_tests.rs"]
mod crew_manual_checks_tests;
#[path = "review/crew_review.rs"]
mod crew_review;
#[path = "review/crew_review_controls.rs"]
mod crew_review_controls;
#[cfg(test)]
#[path = "review/crew_review_migration_tests.rs"]
mod crew_review_migration_tests;
#[path = "review/crew_review_publications.rs"]
mod crew_review_publications;

#[path = "lessons/crew_backtest.rs"]
mod crew_backtest;
#[cfg(test)]
#[path = "lessons/crew_backtest_tests.rs"]
mod crew_backtest_tests;
#[path = "lessons/crew_eval_samples.rs"]
mod crew_eval_samples;
#[cfg(test)]
#[path = "lessons/crew_eval_samples_tests.rs"]
mod crew_eval_samples_tests;
#[path = "lessons/crew_lessons.rs"]
mod crew_lessons;
#[cfg(test)]
#[path = "lessons/crew_lessons_tests/mod.rs"]
mod crew_lessons_tests;
#[path = "lessons/crew_skill_proposals.rs"]
mod crew_skill_proposals;
#[cfg(test)]
#[path = "lessons/crew_skill_proposals_tests.rs"]
mod crew_skill_proposals_tests;

#[path = "planning/crew_added_lanes.rs"]
mod crew_added_lanes;
#[path = "planning/crew_checkpoint_requests.rs"]
mod crew_checkpoint_requests;
#[path = "planning/crew_counterexample_comparisons.rs"]
mod crew_counterexample_comparisons;
#[path = "planning/crew_counterexample_findings.rs"]
mod crew_counterexample_findings;
#[path = "planning/crew_counterexample_reality.rs"]
mod crew_counterexample_reality;
#[path = "planning/crew_counterexample_retention.rs"]
mod crew_counterexample_retention;
#[path = "planning/crew_counterexamples.rs"]
mod crew_counterexamples;
#[path = "planning/crew_immunity/mod.rs"]
mod crew_immunity;
pub use crew_counterexample_comparisons::{ComparisonRuleWrite, counterexample_comparison_digest};
pub(crate) use crew_counterexample_reality::validate_import;
pub use crew_counterexample_reality::{
    GateCommandReceipt, GateReceipt, RealityBindingEvidence, RealityBindingIdentity,
    RealityBindingState, RealityCandidateBinding, RealityComparisonBinding, gate_receipt_digest,
    reality_binding_digest, reality_binding_evidence_digest, reality_measurement_digest,
};
#[path = "planning/crew_decisions/mod.rs"]
pub mod crew_decisions;
#[path = "planning/crew_deliverables.rs"]
mod crew_deliverables;
#[path = "planning/crew_direct_messages.rs"]
mod crew_direct_messages;
#[path = "planning/crew_futures.rs"]
mod crew_futures;
#[path = "planning/crew_goal/mod.rs"]
pub(super) mod crew_goal;
#[path = "planning/crew_goal_candidate.rs"]
mod crew_goal_candidate;
#[path = "planning/crew_oracle.rs"]
mod crew_oracle;
#[cfg(test)]
#[path = "planning/crew_oracle_tests.rs"]
mod crew_oracle_tests;
#[path = "planning/crew_plan_steps/mod.rs"]
pub(super) mod crew_plan_steps;
#[path = "planning/crew_workflows.rs"]
mod crew_workflows;
pub use crew_workflows::{MAX_CREW_WORKFLOWS, crew_workflow_revision};

pub(super) use crew::read_object;
pub use crew::{CrewPinnedRef, CrewTask};
pub use crew_added_lanes::AddedLane;
pub use crew_autonomy::{AreaChange, AreaEvent, AreaMode, AreaWrite};
pub use crew_autonomy_person::{PersonWrite, Seen};
pub use crew_autopilot::{AutopilotEvent, EVENT_KINDS};
pub use crew_background::{
    BackgroundReviewRow, BackgroundRow, BackgroundRunRow, NewBackground,
    PER_PROJECT_MAX as BACKGROUND_PER_PROJECT_MAX, RunEnd, Unwound,
};
pub use crew_background_watch::{
    NewWatchChange, WATCHES_PER_PROJECT_MAX, WatchChangeRow, WatchRaisedRow, WatchStateRow,
};
pub use crew_backtest::{
    BacktestLaneRow, BacktestResultRow, BacktestRunRow, BacktestState, LaneState,
    MOST_BUDGET_TOKENS, NewLane, ResultOutcome,
};
pub use crew_bus::{CrewBusEvent, CrewDelivery, FactWrite};
pub use crew_cancel::CancelStart;
pub use crew_capacity::{SampleBatch, SampledTask};
pub use crew_checkpoint_requests::{
    CHECKPOINT_NOTE_CHARS, CHECKPOINT_REQUESTS_LIMIT, CrewCheckpointRequest,
    NewCrewCheckpointRequest,
};
pub use crew_deliverables::{
    CrewDeliverable, DELIVERABLE_PATH_CHARS, DELIVERABLES_LIMIT, NewCrewDeliverable,
};
pub use crew_direct_messages::{DIRECT_MESSAGES_LIMIT, NewDirectBotMessage};
pub use crew_dispatch_intents::{
    DISPATCH_KEY_RETENTION_SECS, DISPATCH_ORPHAN_GRACE_SECS, DispatchIntentRecord,
    DispatchReservation, MAX_DISPATCH_KEYS_PER_PROJECT,
};
pub use crew_escape_checks::{CheckFinish, CheckProposal, EscapeCheckRecord};
pub use crew_escape_person::{EVENTS_PER_PROJECT_MAX, EscapeDecision};
pub use crew_escape_scan::{EscapesAdded, PossibleEscape};
pub use crew_escapes::{
    ESCAPES_PER_PROJECT_MAX, EVENTS_PER_ESCAPE_MAX, EscapeEventRecord, EscapeRecord,
    EscapeReportData, EscapeReportMerge, EscapeTally,
};
pub use crew_eval_samples::CrewEvalSample;
pub use crew_finding_dismissals::FindingDismissal;
#[cfg(any(test, feature = "test-support"))]
pub use crew_flow::last_events_sql;
pub use crew_flow::{
    DELIVERY_WINDOW, LIVE_WORKERS_MAX, LiveWorker, MESSAGE_WINDOW, MemberTimes, SubagentThreadRow,
};
pub use crew_flow_batch::SQL_IN_CHUNK;
pub use crew_guard::ENTRIES_MAX as GUARD_ENTRIES_MAX;
pub use crew_head_proofs::{HeadProof, ProofOutcome};
pub use crew_lessons::{CrewLesson, EVIDENCE_MAX, LessonEvidence, NewCrewLesson, UNDO_SECS};
pub use crew_manual_checks::{ManualCheck, ManualCheckState, NOTE_MAX as MANUAL_CHECK_NOTE_MAX};
pub use crew_merge_corrections::ForgeCorrection;
pub use crew_merge_forge::{ForgeMerge, ForgePhase, ForgeResolution, usable_pull_url};
pub use crew_merges::{MergeEntry, MergeRecord, MergeStateMove, OPEN_MERGE_STATES};
pub use crew_needs_you::*;
pub use crew_oracle::{OracleRunRecord, StoredOracleCheck, StoredOracleSurvivor};
pub use crew_paused_starts::{PAUSED_STARTS_PER_PROJECT, PausedStartRow};
pub use crew_provenance::StoredHunk;
pub use crew_resume::ResumeOutcome;
pub use crew_resume::{Lane, lane};
pub use crew_review::{CrewFix, CrewReview, FindingRepro, StoredFinding};
pub use crew_review_controls::{ReviewConsent, ReviewControl};
pub use crew_review_publications::{Publication, PublicationState};
pub use crew_run_signatures::CrewRunSignature;
pub use crew_runs::CrewRun;
pub use crew_skill_proposals::{
    CrewSkillProposal, NewCrewSkillProposal, PROPOSAL_TEXT_MAX, ReadyLessonGroup,
    proposal_group_key,
};
pub use crew_solo_merges::{NewSoloMerge, SoloMergeRecord};
pub use crew_task_checks::{CrewTaskCheck, MAX_SAVED_CHECKS_PER_TASK, NewCrewTaskCheck};
