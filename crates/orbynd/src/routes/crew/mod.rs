//! Crew (Preview) over HTTP: the Preview flag, background crews' state (`/api/crew/background`: list, read, create, update, on, off,
//! delete, the runs, one run with its crew, a watch's last check and change history, Run now, which starts one run by hand, and the
//! acknowledgement that settles a run's waiting review; nothing fires a trigger on its own), Autopilot's modes, trust, risk, the
//! merge queue, the watch on
//! main, the digest, the approval ledger, the trip wires and the guards, and three reads of the repository's data classes (`/api/crew/classes`,
//! `/api/crew/classes/test`, `/api/crew/route/{task}`). Transport only: `orbyn_core::crew` builds every view and
//! owns every rule.
//!
//! **Flag off, nothing here exists.** Every route sits behind [`preview_gate`], which answers exactly what the fallback answers
//! for a route that is not there, and the core's own functions check the flag again. `routes/crew_tests.rs` walks the whole
//! route table, so a `/api/crew` route registered without the gate fails there.
//!
//! **Writes only through the core's guards.** The only routes that change anything are in `orbyn_core::crew::changes::STATE_CHANGING`
//! (the marker Autopilot's N1 refuses by path), each with its guard in [`guards::guards`]. No route takes a command from the client or runs
//! one. The typed `/tasks/{id}/merge` route requests Core-owned forge queue/process/watch operations with stored targets and
//! person-owned startup CI policy; it grants no agent direct merge authority. A local compatibility revert runs only the repository's own checks (`.orbyn/crew.json` at the commit before the
//! merge, a commit the crew did not write) in a scratch checkout under the data folder, which is always removed, and then moves the
//! local branch by compare-and-swap; it is refused when a later merge needs the merge, when the branch is checked out anywhere or
//! no longer holds the merge. It refuses forge records, which need a corrective PR. The repository and branch come from the stored merge, never from the
//! request, and the request must name the whole merge commit it was shown. Writes are refused for a remote viewer, as the account's
//! are. The Preview flag is never settable from here.
//!
//! **The blast-radius guard's lists** (`/api/crew/guard/targets`, `.../add`, `.../{id}/remove`, and the read-only `/api/crew/guard/test`)
//! live on this device. Adding a `safe` target or removing a `prod` one loosens the guard and needs the desktop presence grant
//! approving once needs; until the shell's dialog for it exists every caller gets `desktop_required` or `presence_required` for
//! those two. Tightening needs no grant. A remote viewer reads and is refused the writes.
//!
//! The same marker makes Autopilot refuse an agent's request to any of these paths (N1), so a worker cannot answer for the person.
//!
//! **No agent approves; a person may approve once.** A command the chain denied is held (`GET /api/crew/approvals/held`). The person
//! may approve that exact command once (`POST /api/crew/approvals/{id}/approve-once`), deny it or dismiss it. Approving needs the
//! person's click in the desktop app's own native dialog: the shell records a one-time grant with the service on the channel only
//! the shell holds, and the page sends the grant's nonce in `x-orbyn-confirm`. A service without a desktop shell, and a remote one,
//! answers `403 desktop_required`; a missing, wrong, used, expired or mismatched nonce is `403 presence_required` and does not use
//! the grant up. No caller that only speaks HTTP to the service can approve once, with or without the service token. This is not
//! OS-level presence (docs/crew.md, "Approving once: local presence"). Deny and dismiss need no grant (they only refuse), so a
//! token holder can deny or dismiss a hold, never approve one; their ledger rows say `local_caller`, not `person`. Remote viewers
//! are refused for all three. Every Crew route that changes state also needs the person key (`routes/classes.rs`), so a worker that
//! read the service token gets `403 person_required`; the Preview flag is for readiness, not for worker-proofing. What #441 still
//! holds is the Windows sandbox and the store read.

#[cfg(test)]
mod counterexample_guards;
mod guards;
mod handlers;

#[cfg(test)]
pub use guards::guards;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::{Next, from_fn_with_state};
use axum::response::Response;
use axum::routing::{get, post, put};

use crate::http::{ApiFailure, AppState};

use handlers::{approvals, autopilot, background, review, tasks};

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route(
            "/api/crew/settings/engine-tiers/save",
            post(review::set_engine_tiers),
        )
        .route(
            "/api/crew/flow/tasks/{id}/lanes",
            post(review::add_review_lane),
        )
        .route(
            "/api/crew/flow/tasks/{id}/lanes/cancel",
            post(review::cancel_added_lane),
        )
        .route(
            "/api/crew/review/{task_id}/consent",
            post(review::review_consent),
        )
        .route(
            "/api/crew/review/{task_id}/remove-lane",
            post(review::remove_review_lane),
        )
        .route(
            "/api/crew/flow/findings/{id}/dismiss",
            post(review::dismiss_flow_finding),
        )
        .route("/api/crew/autopilot/mode", put(autopilot::set_mode))
        .route(
            "/api/crew/autopilot/digest/schedule/set",
            post(autopilot::set_digest_schedule),
        )
        .route("/api/crew/autopilot/confirm", post(autopilot::confirm))
        .route(
            "/api/crew/autopilot/merge-queue/{task_id}/resolve",
            post(autopilot::forge_resolve),
        )
        .route(
            "/api/crew/autopilot/review/{task_id}/looks-good",
            post(autopilot::looks_good),
        )
        .route(
            "/api/crew/autopilot/review/{task_id}/comment",
            post(autopilot::comment),
        )
        .route(
            "/api/crew/autopilot/review/{task_id}/comment-preview",
            post(autopilot::comment_preview),
        )
        .route(
            "/api/crew/autopilot/review/{task_id}/revert",
            post(autopilot::revert),
        )
        .route(
            "/api/crew/approvals/{id}/approve-once",
            post(approvals::approve_once),
        )
        .route("/api/crew/approvals/{id}/deny", post(approvals::deny_held))
        .route(
            "/api/crew/approvals/{id}/dismiss",
            post(approvals::dismiss_held),
        )
        .route(
            "/api/crew/approvals/second-engine/{id}/dismiss",
            post(approvals::dismiss_second_engine_notice),
        )
        .route(
            "/api/crew/background/create",
            post(background::background_create),
        )
        .route(
            "/api/crew/background/{id}/update",
            post(background::background_update),
        )
        .route(
            "/api/crew/background/{id}/enable",
            post(background::background_enable),
        )
        .route(
            "/api/crew/background/{id}/disable",
            post(background::background_disable),
        )
        .route(
            "/api/crew/background/{id}/delete",
            post(background::background_delete),
        )
        .route(
            "/api/crew/background/{id}/run-now",
            post(background::background_run_now),
        )
        .route(
            "/api/crew/background/runs/{id}/acknowledge",
            post(background::background_acknowledge),
        )
        .route("/api/crew/tasks", post(tasks::start_from_brief))
        .route("/api/crew/tasks/{id}/cancel", post(tasks::cancel_task))
        .route(
            "/api/crew/projects/{id}/pinned-ref/confirm",
            post(review::pinned_ref_confirm),
        )
        .route(
            "/api/crew/projects/{id}/pinned-ref/reset",
            post(review::pinned_ref_reset),
        )
        .route(
            "/api/crew/projects/{id}/worker-provider/set",
            post(review::worker_provider_set),
        )
        .route("/api/crew/profile/apply", post(autopilot::apply_profile))
        .route("/api/crew/guard/targets/add", post(approvals::guard_add))
        .route(
            "/api/crew/guard/targets/{id}/remove",
            post(approvals::guard_remove),
        )
        .merge(super::crew_areas::routes())
        .merge(super::crew_backtest::writes())
        .merge(super::crew_capacity::writes())
        .merge(super::crew_channel::writes())
        .merge(super::crew_context_restore::writes())
        .merge(super::crew_always_on::writes())
        .merge(super::crew_workspaces::writes())
        .merge(super::crew_reality::writes())
        .merge(super::crew_briefing::writes())
        .merge(super::crew_maintenance::writes())
        .merge(super::crew_continuity::writes())
        .merge(super::crew_counterexamples::routes())
        .merge(super::crew_selection::writes())
        .merge(super::crew_decisions::routes())
        .merge(super::crew_workflows::writes())
        .merge(super::crew_futures::routes())
        .merge(super::crew_time_machine::routes())
        .merge(super::crew_escapes::writes())
        .merge(super::crew_lessons::writes())
        .merge(super::crew_rule_proposals::writes())
        .merge(super::crew_oracle::writes())
        .merge(super::crew_skill_proposals::writes())
        .merge(super::crew_tasks::writes())
        .merge(super::crew_map::writes())
        .route(
            "/api/crew/tasks/{id}/rerun-checks",
            post(tasks::rerun_checks),
        )
        .route("/api/crew/tasks/{id}/prove-head", post(tasks::prove_head))
        .route("/api/crew/tasks/{id}/checks", post(tasks::add_task_check))
        .route(
            "/api/crew/flow/runs/{id}/verify",
            post(super::crew_tasks::verify_run),
        )
        .route(
            "/api/crew/tasks/{id}/checks/{check}/decide",
            post(tasks::decide_manual_check),
        )
        .route(
            "/api/crew/tasks/{id}/retry-elsewhere",
            post(tasks::retry_elsewhere),
        )
        .route("/api/crew/tasks/{id}/reassign", post(tasks::reassign))
        .route("/api/crew/needs-you/answer", post(tasks::needs_you_answer))
        .route(
            "/api/crew/needs-you/dismiss",
            post(tasks::needs_you_dismiss),
        )
        .route("/api/crew/needs-you/notify", post(tasks::needs_you_notify))
        .route(
            "/api/crew/autopilot/digest/claim",
            post(autopilot::digest_claim),
        )
        .route("/api/crew/lead/{thread_id}/close", post(tasks::lead_close))
        .route("/api/crew/tasks/{id}/merge", post(tasks::merge_request));
    // Debug builds only, and only for the flag the service started with (`ORBYN_DEV_SEED_PROPOSALS`,
    // `ORBYN_DEV_SEED_MERGES`): a release build has no module to merge, and an ordinary debug run registers nothing,
    // so the routes are absent from the table.
    #[cfg(debug_assertions)]
    let writes = writes.merge(super::crew_dev::routes(
        state.core.config.dev_seed_proposals,
        state.core.config.dev_seed_merges,
    ));
    let writes = writes.route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route("/api/crew/preview", get(autopilot::preview))
        .route("/api/crew/autopilot", get(autopilot::modes))
        .route("/api/crew/autopilot/guards", get(autopilot::guards))
        .route("/api/crew/autopilot/risk/{task_id}", get(autopilot::risk))
        .route("/api/crew/autopilot/review", get(autopilot::review_queue))
        .route(
            "/api/crew/autopilot/review/{task_id}/revert-check",
            get(autopilot::revert_check),
        )
        .route(
            "/api/crew/autopilot/merge-queue",
            get(autopilot::merge_queue),
        )
        .route("/api/crew/autopilot/watch", get(autopilot::watch))
        .route("/api/crew/autopilot/digest", get(autopilot::digest))
        .route(
            "/api/crew/autopilot/digest/schedule",
            get(autopilot::digest_schedule),
        )
        .route("/api/crew/autopilot/areas", get(autopilot::areas))
        .route(
            "/api/crew/autopilot/areas/history",
            get(autopilot::area_history),
        )
        .route("/api/crew/autopilot/thresholds", get(autopilot::thresholds))
        .route("/api/crew/approvals", get(approvals::approvals))
        .route("/api/crew/approvals/held", get(approvals::held))
        .route(
            "/api/crew/approvals/second-engine",
            get(approvals::second_engine_notices),
        )
        .route("/api/crew/stops", get(approvals::stops))
        .route("/api/crew/trust", get(autopilot::trust))
        .route("/api/crew/dashboard", get(autopilot::dashboard))
        .route(
            "/api/crew/dashboard/projects",
            get(autopilot::dashboard_projects),
        )
        .route("/api/crew/needs-you", get(tasks::needs_you))
        .route("/api/crew/lead/{thread_id}/live", get(tasks::lead_live))
        .route("/api/crew/background", get(background::background_list))
        // The literal `runs` segment wins over `{id}`: a run read never reaches the crew read. Ids are generated, so a crew
        // can never be named `runs`.
        .route(
            "/api/crew/background/runs/{run_id}",
            get(background::background_run_detail),
        )
        .route("/api/crew/background/{id}", get(background::background_get))
        .route(
            "/api/crew/background/{id}/runs",
            get(background::background_runs),
        )
        .route(
            "/api/crew/background/{id}/watch",
            get(background::background_watch),
        )
        .route(
            "/api/crew/background/{id}/watch/changes",
            get(background::background_watch_changes),
        )
        .route("/api/crew/guard/targets", get(approvals::guard_targets))
        .route("/api/crew/guard/test", get(approvals::guard_test))
        .route(
            "/api/crew/projects/{id}/pinned-ref",
            get(review::pinned_ref),
        )
        .route(
            "/api/crew/projects/{id}/worker-provider",
            get(review::worker_provider),
        )
        .route("/api/crew/classes", get(review::classes))
        .route("/api/crew/classes/test", get(review::classes_test))
        .route("/api/crew/route/{task_id}", get(review::route_view))
        .route(
            "/api/crew/review/{task_id}/controls",
            get(review::review_controls),
        )
        .route("/api/crew/settings/engine-tiers", get(review::engine_tiers))
        .merge(super::crew_capacity::reads())
        .merge(super::crew_channel::reads())
        .merge(super::crew_context_restore::reads())
        .merge(super::crew_always_on::reads())
        .merge(super::crew_workspaces::reads())
        .merge(super::crew_reality::reads())
        .merge(super::crew_briefing::reads())
        .merge(super::crew_maintenance::reads())
        .merge(super::crew_continuity::reads())
        .merge(super::crew_selection::reads())
        .merge(super::crew_tool_groups::reads())
        .merge(super::crew_direct_attachments::reads())
        .merge(super::crew_workflows::reads())
        .merge(writes)
        .merge(super::crew_backtest::reads())
        .merge(super::crew_tasks::routes())
        .merge(super::crew_board::routes())
        .merge(super::crew_escapes::routes())
        .merge(super::crew_lessons::routes())
        .merge(super::crew_rule_proposals::reads())
        .merge(super::crew_oracle::reads())
        .merge(super::crew_skill_proposals::routes())
        .merge(super::crew_map::routes())
        .layer(from_fn_with_state(state, preview_gate))
}

/// With the flag off the route is not there: the same answer as any other path nothing serves, for every method (a wrong one
/// included, which is why this is a `layer` and not a `route_layer`).
pub(super) async fn preview_gate(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiFailure> {
    if !state.core.config.crew_preview {
        return Err(ApiFailure::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "No such route.",
        ));
    }
    Ok(next.run(request).await)
}

/// A remote viewer reads; the person at this computer answers.
async fn local_only(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiFailure> {
    if state.remote && request.uri().path().ends_with("/approve-once") {
        return Err(ApiFailure::forbidden(
            "desktop_required",
            "Approving a command needs the Orbyn desktop app on this computer.",
        ));
    }
    if state.remote {
        return Err(ApiFailure::forbidden(
            "local_only",
            "Do this from the computer the app runs on.",
        ));
    }
    Ok(next.run(request).await)
}
