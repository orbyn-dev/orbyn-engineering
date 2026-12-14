//! The class of every protected route: `Local` is opened by the service token alone, `Person` is a route where acting as
//! the person matters (design: `docs/worker-token-isolation.md`, #441). A `Person` route listed in [`ENFORCED`] also needs
//! this launch's person key (`x-orbyn-person`), which only the desktop shell holds. Browser mode and the CLI cannot use an
//! enforced route (owner ruling): the answer is `403 desktop_required`. Since step 3 every `Person` route is enforced, and a
//! test fails for a `Person` route that is not.
//!
//! The rule for `Person`: the route decides or grants something only the person may (an approval, a trust or policy
//! grant, redaction), acts on the person's files or shell, moves a checkout (initialises git, creates or switches a branch or
//! ref: ruling F3, so a service-token agent cannot move the checkout under the person), replaces the app, or writes account or Crew state behind
//! `local_only`. Reads, an engine's own thread work and settings that grant nothing stay `Local`. The exception is a read that returns a secret itself: `GET /api/settings/secrets/patterns/{id}` returns a
//! pattern's text, which can be the secret spelled out, so a service-token agent must not read it.
//!
//! Left `Local` on purpose: `POST /api/threads/{id}/git/action` (push). Two routes are `Local` as a whole but check the key
//! in their handler for part of the request, listed in [`FIELD_LEVEL`]: `POST /api/projects/{id}/pulls/{number}/checkout` when its
//! body has `worktree: false` (a switch in the project's checkout), `POST /api/threads/{id}/runs` when its body raises
//! `permission_mode` above the thread's current mode, and `POST /agui/threads/{id}` when its `resume[]` is non-empty (it
//! answers an interrupt, as `decide` does). `/agui/threads/{id}` reads only `threadId`, `runId` and `resume`; `queue` and
//! `steer` take model, effort and options but no `permission_mode`. `PATCH /api/threads/{id}` also takes it and is `Person`
//! as a whole.
//!
//! `Person` routes are listed here with a reason each. Every other protected route is `"local"` in `tests/routes.json`,
//! one line each, so a new route must be classified in a diff: the route-table test fails for a route with no class.
//!
//! The terminal sockets are `GET` routes a browser opens with `new WebSocket`, which cannot set a header, and the key must
//! not be in the URL. The page offers it as the subprotocol `orbyn.person.<key>` beside `orbyn.v1` (the only one the upgrade
//! answers); [`require_person`] reads it on an upgrade request only (`http/access.rs`).
//!
//! To add a `Person` route: one row in [`PERSON`], one line in [`ENFORCED`], one in the web client's list
//! (`web/src/api/personKey.ts`), and a row in `tests/routes.json`. Tests fail for an entry that is not a `Person` route or not
//! a registered route, and for a `Person` route that is not enforced.

use axum::body::Body;
use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use std::sync::Arc;

use crate::http::ApiFailure;
use crate::http::access::Access;

/// The `Person` routes that need the person key. Each must also be in [`PERSON`], and every `PERSON` route is here.
pub const ENFORCED: &[(&str, &str)] = &[
    // Account (behind its own local_only layer).
    ("POST", "/api/account/approvals/{id}/approve"),
    ("POST", "/api/account/approvals/{id}/deny"),
    ("POST", "/api/account/confirm"),
    ("POST", "/api/account/confirm/cancel"),
    ("POST", "/api/account/connect"),
    ("POST", "/api/account/connect/later"),
    ("POST", "/api/account/connect/seen"),
    ("POST", "/api/account/connect/use-account"),
    ("POST", "/api/account/connect/use-device"),
    ("DELETE", "/api/account/devices/{id}"),
    ("POST", "/api/account/ended/seen"),
    ("POST", "/api/account/sign-in"),
    ("POST", "/api/account/sign-in/approval"),
    ("POST", "/api/account/sign-in/cancel"),
    ("POST", "/api/account/sign-in/digits"),
    ("POST", "/api/account/sign-in/second-factor"),
    ("POST", "/api/account/sign-out"),
    ("POST", "/api/account/sign-out-everywhere"),
    ("POST", "/api/account/sign-up/code"),
    ("POST", "/api/account/sign-up/invite"),
    ("POST", "/api/account/sign-up/resend"),
    ("POST", "/api/account/sign-up/start"),
    ("POST", "/api/account/sync/now"),
    ("POST", "/api/account/sync/pause"),
    ("POST", "/api/account/sync/resume"),
    // Crew person writes (behind local_only).
    ("POST", "/api/crew/backtest/settings"),
    ("POST", "/api/crew/backtest/start"),
    ("POST", "/api/crew/backtest/{id}/stop"),
    ("POST", "/api/crew/capacity/settings"),
    ("POST", "/api/crew/capacity/tasks/{id}"),
    ("POST", "/api/crew/oracle/settings"),
    ("POST", "/api/crew/oracle/tasks/{id}/run"),
    ("POST", "/api/crew/approvals/second-engine/{id}/dismiss"),
    ("POST", "/api/crew/approvals/{id}/approve-once"),
    ("POST", "/api/crew/approvals/{id}/deny"),
    ("POST", "/api/crew/approvals/{id}/dismiss"),
    ("POST", "/api/crew/autopilot/areas/follow"),
    ("POST", "/api/crew/autopilot/areas/override"),
    ("POST", "/api/crew/autopilot/confirm"),
    ("PUT", "/api/crew/autopilot/mode"),
    ("POST", "/api/crew/autopilot/digest/schedule/set"),
    ("POST", "/api/crew/autopilot/merge-queue/{task_id}/resolve"),
    ("POST", "/api/crew/autopilot/review/{task_id}/comment"),
    ("POST", "/api/crew/autopilot/review/{task_id}/looks-good"),
    ("POST", "/api/crew/autopilot/review/{task_id}/revert"),
    ("POST", "/api/crew/background/create"),
    ("POST", "/api/crew/background/runs/{id}/acknowledge"),
    ("POST", "/api/crew/background/{id}/delete"),
    ("POST", "/api/crew/background/{id}/disable"),
    ("POST", "/api/crew/background/{id}/enable"),
    ("POST", "/api/crew/background/{id}/run-now"),
    ("POST", "/api/crew/background/{id}/update"),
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
    ("POST", "/api/crew/flow/findings/{id}/dismiss"),
    ("POST", "/api/crew/flow/messages/send"),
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
    ("PUT", "/api/crew/settings"),
    ("PUT", "/api/crew/projects/{id}/futures"),
    ("POST", "/api/crew/projects/{id}/futures/preview"),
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
    ("POST", "/api/crew/projects/{id}/decisions"),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/supersede",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/evidence",
    ),
    ("DELETE", "/api/crew/projects/{id}/decisions/{decision_id}"),
    ("PUT", "/api/crew/projects/{id}/profile"),
    ("DELETE", "/api/crew/projects/{id}/profile"),
    ("POST", "/api/crew/projects/{id}/profile/probe"),
    ("POST", "/api/crew/threads/{id}/channel/post"),
    ("POST", "/api/crew/threads/{id}/bots/{bot_id}/stop"),
    ("POST", "/api/crew/threads/{id}/goal"),
    ("POST", "/api/crew/threads/{id}/goal/start"),
    ("POST", "/api/crew/threads/{id}/stop-all"),
    ("POST", "/api/crew/flow/tasks/{id}/lanes"),
    ("POST", "/api/crew/flow/tasks/{id}/lanes/cancel"),
    ("POST", "/api/crew/review/{task_id}/consent"),
    ("POST", "/api/crew/review/{task_id}/remove-lane"),
    ("POST", "/api/crew/settings/engine-tiers/save"),
    ("POST", "/api/crew/tasks"),
    ("POST", "/api/crew/tasks/{id}/cancel"),
    ("POST", "/api/crew/tasks/{id}/merge"),
    ("POST", "/api/crew/tasks/{id}/rerun-checks"),
    ("POST", "/api/crew/tasks/{id}/prove-head"),
    ("POST", "/api/crew/tasks/{id}/checks"),
    ("POST", "/api/crew/tasks/{id}/checks/{check}/decide"),
    ("POST", "/api/crew/tasks/{id}/retry-elsewhere"),
    ("POST", "/api/crew/tasks/{id}/reassign"),
    ("POST", "/api/crew/flow/tasks/{id}/artifacts/prune"),
    ("POST", "/api/crew/lead/{thread_id}/close"),
    ("POST", "/api/crew/needs-you/answer"),
    // Code Mode: stopping a live script run is the person's own stop button (docs/code-mode.md).
    ("POST", "/api/code-runs/{id}/cancel"),
    // Devices: every action is a Person write, and only the person's click installs agent-device
    // or answers an agent's device request (docs/devices.md).
    ("DELETE", "/api/devices/agent-access/grant"),
    ("POST", "/api/devices/agent-access/requests/{id}/answer"),
    ("POST", "/api/devices/tools/agent-device/install"),
    ("POST", "/api/devices/{id}/actions"),
    ("POST", "/api/devices/{id}/push"),
    ("POST", "/api/devices/{id}/restart"),
    ("POST", "/api/devices/{id}/shutdown"),
    ("POST", "/api/devices/{id}/start"),
    ("PUT", "/api/devices/agent-access"),
    ("PUT", "/api/devices/agent-access/grant/paused"),
    ("PUT", "/api/devices/{id}/tools"),
    // Engines, updates, workspace and the shell.
    ("POST", "/api/acp/registry/{id}"),
    ("DELETE", "/api/acp/registry/{id}"),
    ("POST", "/api/engine-host/{family}/restart"),
    ("POST", "/api/engine-host/{family}/stop"),
    ("POST", "/api/engines/custom"),
    ("DELETE", "/api/engines/custom/{id}"),
    ("POST", "/api/engines/probe-binary"),
    ("POST", "/api/engines/update-all"),
    ("POST", "/api/engines/{id}/install"),
    ("POST", "/api/engines/{id}/install-recommended"),
    ("POST", "/api/engines/{id}/native-sessions/delete"),
    ("POST", "/api/engines/{id}/update"),
    (
        "POST",
        "/api/projects/{project_id}/engines/{engine}/notice/acknowledge",
    ),
    ("POST", "/api/threads/{id}/send-without-approvals"),
    ("POST", "/api/shell/actions"),
    ("POST", "/api/updates/app/apply"),
    ("POST", "/api/updates/app/download"),
    ("POST", "/api/updates/apply-all"),
    ("POST", "/api/workspace/rollback"),
    ("POST", "/api/workspace/setup"),
    ("POST", "/api/workspace/update"),
    // Browser profiles: a rename is the person's own action; the other profile routes stay Local.
    ("POST", "/api/browser-profiles/{id}/rename"),
    // Preferences, policy and redaction.
    ("POST", "/api/keybindings/reset"),
    ("POST", "/api/policy/rules"),
    ("DELETE", "/api/policy/rules/{id}"),
    ("PUT", "/api/preferences"),
    ("PUT", "/api/projects/{id}/preferences"),
    ("PUT", "/api/settings/engine-credentials/{engine}"),
    ("PUT", "/api/settings/engine-credentials/{engine}/key"),
    ("POST", "/api/settings/engine-credentials/{engine}/retry"),
    ("DELETE", "/api/settings/engine-credentials/{engine}/key"),
    ("PUT", "/api/settings/preferences"),
    ("POST", "/api/settings/reset-app"),
    ("PUT", "/api/settings/secrets/formats/{id}"),
    ("POST", "/api/settings/secrets/patterns"),
    ("GET", "/api/settings/secrets/patterns/{id}"),
    ("DELETE", "/api/settings/secrets/patterns/{id}"),
    ("PUT", "/api/settings/secrets/patterns/{id}"),
    ("PUT", "/api/settings/secrets/projects/{id}"),
    ("PUT", "/api/settings/secrets/surfaces"),
    // Projects, approvals and questions.
    ("POST", "/api/approvals/{id}/decide"),
    ("GET", "/api/projects/{id}/forge-access"),
    ("PUT", "/api/projects/{id}/forge-access"),
    ("POST", "/api/projects/{id}/git/init"),
    ("POST", "/api/projects/{id}/issue-tracker"),
    ("POST", "/api/projects/{id}/publish"),
    ("POST", "/api/projects/{id}/pulls/close"),
    ("PATCH", "/api/projects/{id}/pulls/{number}"),
    ("POST", "/api/projects/{id}/pulls/{number}/action"),
    ("POST", "/api/projects/{id}/pulls/{number}/checks/rerun"),
    ("POST", "/api/projects/{id}/pulls/{number}/comments"),
    (
        "PATCH",
        "/api/projects/{id}/pulls/{number}/comments/{comment}",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/comments/{comment}/react",
    ),
    ("POST", "/api/projects/{id}/pulls/{number}/labels"),
    ("POST", "/api/projects/{id}/pulls/{number}/reviewers"),
    ("POST", "/api/projects/{id}/pulls/{number}/stack"),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/threads/{thread}/resolve",
    ),
    ("POST", "/api/projects/{id}/pulls/{number}/merge"),
    ("POST", "/api/projects/{id}/pulls/{number}/review"),
    ("POST", "/api/projects/{id}/pulls/{number}/viewed"),
    ("POST", "/api/projects/{id}/pulls/{number}/work-items"),
    ("POST", "/api/projects/{id}/trust"),
    ("POST", "/api/projects/{id}/workflows/{run}/approve"),
    ("DELETE", "/api/projects/{id}/worktrees/{worktree}"),
    (
        "POST",
        "/api/projects/{id}/worktrees/{worktree}/file-actions",
    ),
    ("POST", "/api/questions/{id}/answer"),
    ("POST", "/api/questions/{id}/dismiss"),
    // Scheduled tasks.
    ("POST", "/api/tasks"),
    ("PUT", "/api/tasks/{id}"),
    ("POST", "/api/tasks/{id}/enabled"),
    // Terminal sockets: the key travels as a subprotocol, never in the URL.
    ("GET", "/ws/terminal/{thread_id}"),
    ("GET", "/ws/terminal/{thread_id}/{terminal}"),
    // Threads: console, terminals, scripts, files, computer use, pull requests, permission mode.
    ("PATCH", "/api/threads/{id}"),
    ("POST", "/api/threads/{id}/background-tasks/{task_id}/stop"),
    ("POST", "/api/threads/{id}/branches"),
    ("POST", "/api/threads/{id}/branches/switch"),
    ("POST", "/api/threads/{id}/computer"),
    ("POST", "/api/threads/{id}/console"),
    ("POST", "/api/threads/{id}/terminals/{terminal}/answer"),
    ("POST", "/api/threads/{id}/diff/unstage"),
    ("PUT", "/api/threads/{id}/files/content"),
    ("POST", "/api/threads/{id}/files/mutate"),
    ("POST", "/api/threads/{id}/pulls/{number}/merge"),
    ("POST", "/api/threads/{id}/pulls/{number}/review"),
    ("POST", "/api/threads/{id}/scripts"),
    ("DELETE", "/api/threads/{id}/terminals/{terminal}/blocks"),
    ("POST", "/api/threads/{id}/terminals"),
    ("POST", "/api/threads/{id}/vcs/refs"),
    ("POST", "/api/threads/{id}/vcs/refs/switch"),
    ("POST", "/api/threads/import"),
    ("POST", "/api/threads/{id}/transcripts"),
    ("PUT", "/api/attachments/{id}/source"),
    ("POST", "/api/issues/trackers/{tracker}/connect"),
    ("POST", "/api/issues/trackers/{tracker}/disconnect"),
    ("POST", "/api/issues/item/create"),
    ("POST", "/api/issues/item/comment"),
    ("POST", "/api/issues/item/react"),
    ("POST", "/api/issues/item/update"),
    ("POST", "/api/issues/item/state"),
    ("POST", "/api/issues/start-thread"),
    ("POST", "/api/threads/{id}/issue-links"),
    ("POST", "/api/threads/{id}/issue-links/remove"),
    // Execution profiles (docs/execution-profiles-and-library.md, Part 1).
    ("POST", "/api/profiles"),
    ("PUT", "/api/profiles/default"),
    ("PATCH", "/api/profiles/{id}"),
    ("DELETE", "/api/profiles/{id}"),
    ("PUT", "/api/threads/{id}/profile"),
    ("POST", "/api/crew/profile/apply"),
    ("PUT", "/api/engines/{id}/code-mode"),
    ("POST", "/api/projects/{id}/repos/add-folder"),
    ("POST", "/api/projects/{id}/repos/create"),
    ("POST", "/api/projects/{id}/repos/clone"),
    ("POST", "/api/projects/{id}/repos/scan"),
    ("POST", "/api/projects/{id}/repos/{repo_id}/publish"),
    ("POST", "/api/projects/{id}/repos/{repo_id}/trust"),
    ("POST", "/api/projects/{id}/repos/{repo_id}/setup-git"),
    ("POST", "/api/projects/{id}/repos/{repo_id}/remove"),
    ("POST", "/api/projects/{id}/repos/{repo_id}/clone/cancel"),
    // The personal library (docs/execution-profiles-and-library.md, Part 2).
    ("POST", "/api/library/workflows"),
    ("PATCH", "/api/library/workflows/{id}"),
    ("DELETE", "/api/library/workflows/{id}"),
    ("POST", "/api/library/workflows/{id}/run"),
    ("POST", "/api/library/prompts"),
    ("PATCH", "/api/library/prompts/{id}"),
    ("DELETE", "/api/library/prompts/{id}"),
    ("POST", "/api/library/env-sets"),
    ("PATCH", "/api/library/env-sets/{id}"),
    ("DELETE", "/api/library/env-sets/{id}"),
    ("POST", "/api/library/env-sets/{id}/apply"),
    ("PUT", "/api/library/env-sets/{id}/keys/{key}"),
    ("DELETE", "/api/library/env-sets/{id}/keys/{key}"),
    ("POST", "/api/library/import"),
    ("POST", "/api/projects/{id}/library/suggestions/copy"),
    ("POST", "/api/projects/{id}/repo-threads"),
    ("POST", "/api/threads/{id}/repos"),
    ("DELETE", "/api/threads/{id}/repos/{repo_id}"),
    // Background monitoring and any request to review its evidence are explicit choices.
    ("POST", "/api/threads/{id}/pulls/{number}/step-watch"),
    ("DELETE", "/api/threads/{id}/pulls/{number}/step-watch"),
    ("POST", "/api/threads/{id}/pulls/{number}/step-watch/review"),
    // An attached plan supplies context for future turns.
    ("POST", "/api/threads/{id}/session-plan"),
    ("POST", "/api/threads/{id}/session-plan/continue"),
    // Persistent memory (pass 508): reads are Local, every mutation is a Person write.
    ("POST", "/api/memory"),
    ("PATCH", "/api/memory/{id}"),
    ("POST", "/api/memory/{id}/approve"),
    ("DELETE", "/api/memory/{id}"),
    ("POST", "/api/memory/{id}/restore"),
    // Local artifact inspection: reads bounded header metadata from a single person-selected file.
    ("POST", "/api/tools/inspect-artifact"),
    // Private security review: owner-only scoped reviews and local findings, isolated from shared surfaces.
    ("POST", "/api/projects/{id}/security-reviews/preview"),
    ("GET", "/api/projects/{id}/security-reviews"),
    ("POST", "/api/projects/{id}/security-reviews"),
    ("GET", "/api/projects/{id}/security-reviews/{report_id}"),
    ("DELETE", "/api/projects/{id}/security-reviews/{report_id}"),
    (
        "PATCH",
        "/api/projects/{id}/security-reviews/{report_id}/findings/{finding_id}",
    ),
];

/// Routes that stay `Local` as a whole but check the key in their handler for part of the request body (docs/worker-token-isolation.md,
/// "field-level"): `(method, path, field)`. A test fails for an entry that is not a `local` row of `tests/routes.json`, and
/// the web client sends the key on these routes too (`web/src/api/personKey.ts`).
#[cfg(test)]
pub const FIELD_LEVEL: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/threads/{id}/runs",
        "permission_mode above the thread's current mode (routes/runs.rs)",
    ),
    (
        "POST",
        "/agui/threads/{id}",
        "a non-empty resume[], which answers an interrupt (routes/stream.rs)",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/checkout",
        "worktree false, which switches the project's own checkout (routes/pulls.rs)",
    ),
];

/// Whether a request for this method and matched route pattern needs the person key.
/// A `HEAD` is answered by the route's `GET` handler (status and headers, no body), so it takes the `GET` row: otherwise a
/// service-token agent could ask `HEAD` whether a protected pattern exists.
fn needs_key(method: &str, pattern: &str) -> bool {
    let method = if method == "HEAD" { "GET" } else { method };
    ENFORCED.iter().any(|(m, p)| (*m, *p) == (method, pattern))
        && PERSON.iter().any(|(m, p, _)| (*m, *p) == (method, pattern))
}

/// Refuses an enforced `Person` route without this launch's person key, with 403. Runs after `require_auth`, so a
/// request with no credential still answers 401, and inside the route, so the matched pattern is known.
pub async fn require_person(
    State(access): State<Arc<Access>>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, ApiFailure> {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_owned())
        .filter(|path| needs_key(request.method().as_str(), path));
    if let Some(route) = route
        && let Err(refusal) = access.person_check(request.headers())
    {
        // The row names the method and the matched pattern, never the URL, a header or a body.
        access.audit_person_refusal(
            request.method().as_str(),
            &route,
            None,
            access.caller_class(request.headers()),
        );
        return Err(refusal);
    }
    Ok(next.run(request).await)
}

/// `(method, path, why)` for each `Person` route.
pub const PERSON: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/account/approvals/{id}/approve",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/approvals/{id}/deny",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/confirm",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/confirm/cancel",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect/later",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect/seen",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect/use-account",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/connect/use-device",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "DELETE",
        "/api/account/devices/{id}",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/ended/seen",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in/approval",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in/cancel",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in/digits",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-in/second-factor",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-out",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-out-everywhere",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-up/code",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-up/invite",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-up/resend",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sign-up/start",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sync/now",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sync/pause",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/account/sync/resume",
        "the person's account identity, sign-in, devices or sync, behind the account's own local_only layer",
    ),
    (
        "POST",
        "/api/acp/registry/{id}",
        "installs an agent from the registry",
    ),
    (
        "DELETE",
        "/api/acp/registry/{id}",
        "removes an agent the person installed from the registry",
    ),
    (
        "DELETE",
        "/api/devices/agent-access/grant",
        "revokes a thread's permission for an agent to drive a device",
    ),
    (
        "POST",
        "/api/devices/agent-access/requests/{id}/answer",
        "the person's once, thread or deny answer to an agent's device request",
    ),
    (
        "PUT",
        "/api/devices/agent-access",
        "turns the person's agent-device access switch on or off",
    ),
    (
        "PUT",
        "/api/devices/agent-access/grant/paused",
        "the person takes a device over from the agent that holds a grant for it, or hands it back",
    ),
    (
        "POST",
        "/api/approvals/{id}/decide",
        "the person's yes or no on an engine's request; a worker must not approve itself (owner ruling)",
    ),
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
    (
        "POST",
        "/api/crew/projects/{id}/pinned-ref/confirm",
        "Crew write behind local_only: the person confirms the project's default-branch commit that class rules are read from",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/pinned-ref/reset",
        "Crew write behind local_only: the person clears the project's remembered default-branch commit",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/worker-provider/set",
        "Crew write behind local_only: the person chooses whether a project's workers stay on the lead's provider or may go to any allowed one",
    ),
    (
        "PUT",
        "/api/crew/settings",
        "Crew write behind local_only: the person updates global Crew defaults and default bot roster",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/futures",
        "Crew Futures: person key, local only, Preview, acknowledge legacy enable requests and reject disable requests",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/preview",
        "Crew Futures: person key, local only, Preview, freeze a bounded experiment in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/start",
        "Crew Futures: person key, local only, Preview, start only the matching frozen input",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/decide",
        "Crew Futures: person key, local only, Preview, record an owner choice against the current input digest",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/cancel",
        "Crew Futures: person key, local only, Preview, cancel one experiment belonging to this project",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/futures/{experiment}",
        "Crew Futures: person key, local only, Preview, delete a stopped experiment belonging to this project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/policy",
        "Crew Continuity: person key, local only, Preview, configure strict or explicitly authorized fallback targets for a bot in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/resume",
        "Crew Continuity: person key, local only, Preview, explicitly resume a paused worker checkpoint",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/abandon",
        "Crew Continuity: person key, local only, Preview, abandon a worker checkpoint",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/continuity/holds/{hold_id}",
        "Crew Continuity: person key, local only, Preview, clear a persisted provider hold early",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions",
        "Crew Decisions: person key, local only, Preview, record a versioned project decision in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/supersede",
        "Crew Decisions: person key, local only, Preview, supersede an active decision version atomically",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/evidence",
        "Crew Decisions: person key, local only, Preview, attach revision-bound verification evidence to a decision",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/decisions/{decision_id}",
        "Crew Decisions: person key, local only, Preview, hard-delete a project decision and cascade derived rows",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/profile",
        "Crew write behind local_only: the person confirms or updates a project's Crew profile and bot roster",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/profile",
        "Crew write behind local_only: the person resets a project's Crew profile to the global defaults",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/profile/probe",
        "Crew write behind local_only: the person triggers SetupProber to propose a project's Crew profile",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/channel/post",
        "Crew write behind local_only: the person posts and routes a message through a Chief of Staff thread channel",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/bots/{bot_id}/stop",
        "Crew write behind local_only: the person stops one delegated Crew bot on a thread without cancelling Chief of Staff",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/goal",
        "Crew write behind local_only: a person pauses, resumes or stops the identified goal in a Team thread",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/goal/start",
        "Crew write behind local_only: a person admits a goal in an interactive Team thread without changing permissions",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/stop-all",
        "Crew write behind local_only: the person stops all delegated Crew bots and clears queued bot tasks on a thread",
    ),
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
        "/api/engine-host/{family}/restart",
        "restarts an engine host, which ends the runs on it and resets its crash history",
    ),
    (
        "POST",
        "/api/engine-host/{family}/stop",
        "stops an engine host, which ends the runs on it",
    ),
    (
        "POST",
        "/api/projects/{project_id}/engines/{engine}/notice/acknowledge",
        "the person's acknowledgement of an engine's one-time notice, which lets runs without approvals start in the project",
    ),
    (
        "POST",
        "/api/threads/{id}/send-without-approvals",
        "runs one turn on an engine that never asks, without the mode the thread saved",
    ),
    (
        "POST",
        "/api/engines/custom",
        "registers a program to run as an engine",
    ),
    (
        "DELETE",
        "/api/engines/custom/{id}",
        "removes an engine the person registered",
    ),
    (
        "POST",
        "/api/engines/probe-binary",
        "runs a program the caller names",
    ),
    (
        "POST",
        "/api/engines/update-all",
        "updates all engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/install",
        "installs engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/install-recommended",
        "installs engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/native-sessions/delete",
        "deletes a native session stored for the person's engine",
    ),
    (
        "POST",
        "/api/engines/{id}/update",
        "updates engine software",
    ),
    (
        "POST",
        "/api/browser-profiles/{id}/rename",
        "the person renames their own browser profile; only the stored name changes, so a profile open in a tab can be renamed",
    ),
    (
        "POST",
        "/api/keybindings/reset",
        "the person resets one of their own keybindings to its built-in default",
    ),
    (
        "POST",
        "/api/policy/rules",
        "adds a rule that can auto-allow an engine's tool calls",
    ),
    (
        "DELETE",
        "/api/policy/rules/{id}",
        "removes a rule the person set; changes what is allowed or asked",
    ),
    (
        "PUT",
        "/api/preferences",
        "changes preferences that can set permission defaults",
    ),
    (
        "PUT",
        "/api/projects/{id}/preferences",
        "changes a project's preferences",
    ),
    (
        "GET",
        "/api/projects/{id}/forge-access",
        "probes the repository with the person's active forge account",
    ),
    (
        "PUT",
        "/api/projects/{id}/forge-access",
        "changes which forge handles this checkout's origin",
    ),
    (
        "POST",
        "/api/projects/{id}/git/init",
        "turns the person's folder into a repository (writes .git in it)",
    ),
    (
        "POST",
        "/api/projects/{id}/issue-tracker",
        "the person chooses the tracker and scope the project's issues come from",
    ),
    (
        "POST",
        "/api/projects/{id}/publish",
        "publishes the project to the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/close",
        "closes pull requests on the forge as the person",
    ),
    (
        "PATCH",
        "/api/projects/{id}/pulls/{number}",
        "edits a pull request on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/action",
        "closes, reopens, reverts or deletes the branch of a pull request as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/comments",
        "posts a comment on the forge as the person",
    ),
    (
        "PATCH",
        "/api/projects/{id}/pulls/{number}/comments/{comment}",
        "edits the person's comment on the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/comments/{comment}/react",
        "reacts on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/labels",
        "changes a pull request's labels on the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/reviewers",
        "requests or removes reviewers on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/stack",
        "merges or updates a stack of pull requests as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/threads/{thread}/resolve",
        "resolves a review thread on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/merge",
        "merges a pull request as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/checks/rerun",
        "re-runs failed jobs of a check on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/review",
        "submits a review, which can approve, as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/viewed",
        "marks a file viewed or unviewed on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/work-items",
        "links or unlinks an Azure Boards work item on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/trust",
        "grants a project's own settings and scripts authority to run",
    ),
    (
        "POST",
        "/api/projects/{id}/workflows/{run}/approve",
        "approves a workflow run on the forge",
    ),
    (
        "DELETE",
        "/api/projects/{id}/worktrees/{worktree}",
        "removes a worktree and every file in it",
    ),
    (
        "POST",
        "/api/projects/{id}/worktrees/{worktree}/file-actions",
        "explorer writes to the person's files",
    ),
    (
        "POST",
        "/api/questions/{id}/answer",
        "the person's answer to an agent's question",
    ),
    (
        "POST",
        "/api/questions/{id}/dismiss",
        "the person's dismissal of an agent's question",
    ),
    (
        "PUT",
        "/api/settings/engine-credentials/{engine}",
        "turns keeping an engine's API key in the keychain off or on",
    ),
    (
        "PUT",
        "/api/settings/engine-credentials/{engine}/key",
        "saves or replaces an engine's API key in the keychain",
    ),
    (
        "POST",
        "/api/settings/engine-credentials/{engine}/retry",
        "asks the keychain again for an engine's API key state",
    ),
    (
        "DELETE",
        "/api/settings/engine-credentials/{engine}/key",
        "removes an engine's API key from the keychain",
    ),
    (
        "PUT",
        "/api/settings/preferences",
        "changes scoped preferences",
    ),
    (
        "POST",
        "/api/settings/reset-app",
        "Erases all local Orbyn app data and resets the database; only the person may run a full app reset.",
    ),
    (
        "PUT",
        "/api/settings/secrets/formats/{id}",
        "turns a redaction format off or on",
    ),
    (
        "POST",
        "/api/settings/secrets/patterns",
        "adds a redaction pattern",
    ),
    (
        "GET",
        "/api/settings/secrets/patterns/{id}",
        "reads a redaction pattern's text, which can be a secret spelled out",
    ),
    (
        "DELETE",
        "/api/settings/secrets/patterns/{id}",
        "removes a redaction pattern",
    ),
    (
        "PUT",
        "/api/settings/secrets/patterns/{id}",
        "edits a redaction pattern",
    ),
    (
        "PUT",
        "/api/settings/secrets/projects/{id}",
        "lets a project's agents read values unredacted",
    ),
    (
        "PUT",
        "/api/settings/secrets/surfaces",
        "turns redaction off or on for a surface",
    ),
    (
        "POST",
        "/api/shell/actions",
        "runs a native shell action as the person",
    ),
    (
        "POST",
        "/api/tasks",
        "creates a scheduled task that runs unattended",
    ),
    (
        "PUT",
        "/api/tasks/{id}",
        "edits a scheduled task that runs unattended",
    ),
    (
        "POST",
        "/api/tasks/{id}/enabled",
        "turns a scheduled task on or off",
    ),
    (
        "PATCH",
        "/api/threads/{id}",
        "can set the thread's permission_mode",
    ),
    (
        "POST",
        "/api/threads/import",
        "creates a thread from a file the person picked: untrusted content that becomes history in their project",
    ),
    (
        "POST",
        "/api/threads/{id}/transcripts",
        "attaches a file the person picked as untrusted context for the thread's next message",
    ),
    (
        "PUT",
        "/api/attachments/{id}/source",
        "sets the app name, title and window text that go into the next prompt as untrusted text, so a service-token agent cannot rewrite a Snap Shot the person has already reviewed",
    ),
    (
        "POST",
        "/api/threads/{id}/background-tasks/{task_id}/stop",
        "stops a running background task on the person's machine",
    ),
    (
        "POST",
        "/api/threads/{id}/branches",
        "creates a branch and switches the person's checkout to it",
    ),
    (
        "POST",
        "/api/threads/{id}/branches/switch",
        "moves the person's checkout to another branch",
    ),
    (
        "POST",
        "/api/threads/{id}/computer",
        "computer use on the person's machine",
    ),
    (
        "POST",
        "/api/threads/{id}/console",
        "runs a command as the person in the thread's checkout",
    ),
    (
        "POST",
        "/api/threads/{id}/terminals/{terminal}/answer",
        "types an answer into a terminal as the person",
    ),
    (
        "POST",
        "/api/threads/{id}/diff/unstage",
        "unstages a hunk in the person's checkout index",
    ),
    (
        "POST",
        "/api/threads/{id}/files/mutate",
        "creates, renames or deletes files in the person's checkout",
    ),
    (
        "PUT",
        "/api/threads/{id}/files/content",
        "writes a file in the person's checkout",
    ),
    (
        "POST",
        "/api/threads/{id}/pulls/{number}/merge",
        "merges a pull request as the person",
    ),
    (
        "POST",
        "/api/threads/{id}/pulls/{number}/review",
        "submits a review, which can approve, as the person",
    ),
    (
        "POST",
        "/api/threads/{id}/scripts",
        "runs a project script as the person",
    ),
    (
        "DELETE",
        "/api/threads/{id}/terminals/{terminal}/blocks",
        "clears the person's own terminal history: the recorded blocks and their output, never the terminal",
    ),
    (
        "POST",
        "/api/threads/{id}/terminals",
        "opens a shell as the person",
    ),
    (
        "POST",
        "/api/threads/{id}/vcs/refs",
        "creates a ref in the person's repository",
    ),
    (
        "POST",
        "/api/threads/{id}/vcs/refs/switch",
        "moves the person's checkout to another ref",
    ),
    (
        "POST",
        "/api/updates/app/apply",
        "replaces the installed app",
    ),
    (
        "POST",
        "/api/updates/app/download",
        "consents to an app download and reserves run admission",
    ),
    (
        "POST",
        "/api/updates/apply-all",
        "installs app and engine updates",
    ),
    (
        "POST",
        "/api/workspace/rollback",
        "rolls back the skills workspace",
    ),
    (
        "POST",
        "/api/workspace/setup",
        "sets up the skills workspace",
    ),
    (
        "POST",
        "/api/workspace/update",
        "updates the skills workspace the engines read",
    ),
    (
        "GET",
        "/ws/terminal/{thread_id}",
        "opens a shell as the person over the socket",
    ),
    (
        "GET",
        "/ws/terminal/{thread_id}/{terminal}",
        "attaches to a person's shell, which takes keystrokes",
    ),
    (
        "POST",
        "/api/issues/trackers/{tracker}/connect",
        "the person connects an issue tracker: a token goes to the keychain and a host is stored",
    ),
    (
        "POST",
        "/api/issues/trackers/{tracker}/disconnect",
        "the person disconnects an issue tracker: its token and host are removed",
    ),
    (
        "POST",
        "/api/issues/start-thread",
        "the person starts a thread from an issue, which creates and links it and queues a message",
    ),
    (
        "POST",
        "/api/threads/{id}/issue-links",
        "the person links a thread to an issue",
    ),
    (
        "POST",
        "/api/threads/{id}/issue-links/remove",
        "the person removes a thread's link to an issue",
    ),
    (
        "POST",
        "/api/issues/item/create",
        "the person creates an issue in their own tracker account",
    ),
    (
        "POST",
        "/api/issues/item/comment",
        "the person writes a comment on an issue in their own tracker account",
    ),
    (
        "POST",
        "/api/issues/item/react",
        "the person adds or takes back a reaction in their own tracker account",
    ),
    (
        "POST",
        "/api/issues/item/update",
        "the person edits an issue's title, body, labels and assignees in their own tracker account",
    ),
    (
        "POST",
        "/api/issues/item/state",
        "the person moves an issue to another of its states in their own tracker account",
    ),
    (
        "POST",
        "/api/profiles",
        "the person saves an execution profile, which can name full access or Autopilot Full",
    ),
    (
        "PUT",
        "/api/profiles/default",
        "sets or clears the default execution profile for new threads and crews",
    ),
    (
        "PATCH",
        "/api/profiles/{id}",
        "the person changes an execution profile, which can name full access or Autopilot Full",
    ),
    (
        "DELETE",
        "/api/profiles/{id}",
        "the person deletes an execution profile",
    ),
    (
        "PUT",
        "/api/threads/{id}/profile",
        "applies a profile to a thread, which can raise its permission mode, or forgets the applied profile",
    ),
    (
        "POST",
        "/api/crew/profile/apply",
        "applies a profile to a crew, which can raise its permission mode and Autopilot mode",
    ),
    (
        "PUT",
        "/api/engines/{id}/code-mode",
        "the person turns Code Mode on or off for an engine, which changes what the engine may call",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/add-folder",
        "the person adds a folder to a project in place; nothing is copied and it starts untrusted",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/create",
        "the person creates a new repository under Orbyn's data",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/clone",
        "the person clones a repository from a remote into Orbyn's data",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/scan",
        "reads a folder or workspace file the person picked, which may be anywhere on disk",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/publish",
        "the person publishes a repository to a host",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/trust",
        "the person trusts a folder, which lets Orbyn run things in it",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/setup-git",
        "the person starts Git in a folder that has none",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/remove",
        "the person stops tracking a repository",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/clone/cancel",
        "the person stops a running clone",
    ),
    (
        "POST",
        "/api/library/workflows",
        "the person saves a library workflow, a command that can later run in their shell",
    ),
    (
        "PATCH",
        "/api/library/workflows/{id}",
        "the person changes a library workflow, a command that can later run in their shell",
    ),
    (
        "DELETE",
        "/api/library/workflows/{id}",
        "the person deletes a library workflow",
    ),
    (
        "POST",
        "/api/library/workflows/{id}/run",
        "starts a library workflow in the person's shell, with the values of its environment sets",
    ),
    (
        "POST",
        "/api/library/prompts",
        "the person saves a library prompt",
    ),
    (
        "PATCH",
        "/api/library/prompts/{id}",
        "the person changes a library prompt",
    ),
    (
        "DELETE",
        "/api/library/prompts/{id}",
        "the person deletes a library prompt",
    ),
    (
        "POST",
        "/api/library/env-sets",
        "the person creates an environment set",
    ),
    (
        "PATCH",
        "/api/library/env-sets/{id}",
        "the person renames an environment set or changes its key names, which deletes the keychain item of a removed key",
    ),
    (
        "DELETE",
        "/api/library/env-sets/{id}",
        "the person deletes an environment set and every keychain value in it",
    ),
    (
        "POST",
        "/api/library/env-sets/{id}/apply",
        "starts a terminal in the person's shell with the saved values of an environment set",
    ),
    (
        "PUT",
        "/api/library/env-sets/{id}/keys/{key}",
        "the person stores a secret value in the OS keychain",
    ),
    (
        "DELETE",
        "/api/library/env-sets/{id}/keys/{key}",
        "the person removes a secret value from the OS keychain",
    ),
    (
        "POST",
        "/api/library/import",
        "imports an untrusted document into the personal library",
    ),
    (
        "POST",
        "/api/projects/{id}/library/suggestions/copy",
        "the person copies an entry from a repository's committed .orbyn/ file into the device library",
    ),
    (
        "POST",
        "/api/projects/{id}/repo-threads",
        "the person starts a thread in several repositories, which creates a worktree and a branch in each",
    ),
    (
        "POST",
        "/api/threads/{id}/repos",
        "the person adds a repository to a thread, which creates a worktree and a branch in it",
    ),
    (
        "DELETE",
        "/api/threads/{id}/repos/{repo_id}",
        "the person removes a repository from a thread, which removes its worktree",
    ),
    (
        "POST",
        "/api/devices/tools/agent-device/install",
        "the person's explicit click installs the optional agent-device beside Orbyn and never on PATH (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/actions",
        "controls a local device and can expose its screen; every action is a Person write (docs/devices.md)",
    ),
    (
        "PUT",
        "/api/devices/{id}/tools",
        "changes a device's own appearance, text size, location or app permissions; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/push",
        "sends a notification payload to an iOS simulator; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/start",
        "boots a local simulator from the person's click; person-only and never reachable through the agent path (docs/devices.md)",
    ),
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

#[cfg(test)]
mod tests;
