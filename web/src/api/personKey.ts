// The person key (#441, docs/worker-token-isolation.md): a per-launch secret only the desktop shell holds. The page asks the
// shell for it through one Tauri command and sends it as `x-orbyn-person` on the routes that need the person, and on no other.
// It is kept in this module's memory only: never in storage, a URL or a log.
import { bridge } from "./bridge.ts";

/** The header the service reads. */
export const PERSON_HEADER = "x-orbyn-person";

/**
 * The routes that send the key: the web side of `ENFORCED` and `FIELD_LEVEL` in `crates/orbynd/src/routes/classes.rs`. Enforcing
 * another person route there is one line, and the same line here. `personKey.test.ts` checks that this list is exactly the
 * service's person rows plus its field-level rows, so a line that names no such route, or a missing one, fails. The terminal
 * sockets (`GET /ws/terminal/...`) are in the list for that check, but they open with `new WebSocket`, which cannot set a
 * header: they offer the key as a subprotocol (`personKeyProtocols`).
 */
export const PERSON_ROUTES: readonly (readonly [method: string, pattern: string])[] = [
  // Account (behind its own local_only layer).
  ["POST", "/api/account/approvals/{id}/approve"],
  ["POST", "/api/account/approvals/{id}/deny"],
  ["POST", "/api/account/confirm"],
  ["POST", "/api/account/confirm/cancel"],
  ["POST", "/api/account/connect"],
  ["POST", "/api/account/connect/later"],
  ["POST", "/api/account/connect/seen"],
  ["POST", "/api/account/connect/use-account"],
  ["POST", "/api/account/connect/use-device"],
  ["DELETE", "/api/account/devices/{id}"],
  ["POST", "/api/account/ended/seen"],
  ["POST", "/api/account/sign-in"],
  ["POST", "/api/account/sign-in/approval"],
  ["POST", "/api/account/sign-in/cancel"],
  ["POST", "/api/account/sign-in/digits"],
  ["POST", "/api/account/sign-in/second-factor"],
  ["POST", "/api/account/sign-out"],
  ["POST", "/api/account/sign-out-everywhere"],
  ["POST", "/api/account/sign-up/code"],
  ["POST", "/api/account/sign-up/invite"],
  ["POST", "/api/account/sign-up/resend"],
  ["POST", "/api/account/sign-up/start"],
  ["POST", "/api/account/sync/now"],
  ["POST", "/api/account/sync/pause"],
  ["POST", "/api/account/sync/resume"],
  // Crew person writes (behind local_only).
  ["POST", "/api/crew/backtest/settings"],
  ["POST", "/api/crew/backtest/start"],
  ["POST", "/api/crew/backtest/{id}/stop"],
  ["POST", "/api/crew/capacity/settings"],
  ["POST", "/api/crew/capacity/tasks/{id}"],
  ["POST", "/api/crew/oracle/settings"],
  ["POST", "/api/crew/oracle/tasks/{id}/run"],
  ["POST", "/api/crew/approvals/second-engine/{id}/dismiss"],
  ["POST", "/api/crew/approvals/{id}/approve-once"],
  ["POST", "/api/crew/approvals/{id}/deny"],
  ["POST", "/api/crew/approvals/{id}/dismiss"],
  ["POST", "/api/crew/autopilot/areas/follow"],
  ["POST", "/api/crew/autopilot/areas/override"],
  ["POST", "/api/crew/autopilot/confirm"],
  ["PUT", "/api/crew/autopilot/mode"],
  ["POST", "/api/crew/autopilot/digest/schedule/set"],
  ["POST", "/api/crew/autopilot/merge-queue/{task_id}/resolve"],
  ["POST", "/api/crew/autopilot/review/{task_id}/comment"],
  ["POST", "/api/crew/autopilot/review/{task_id}/looks-good"],
  ["POST", "/api/crew/autopilot/review/{task_id}/revert"],
  ["POST", "/api/crew/background/create"],
  ["POST", "/api/crew/background/runs/{id}/acknowledge"],
  ["POST", "/api/crew/background/{id}/delete"],
  ["POST", "/api/crew/background/{id}/disable"],
  ["POST", "/api/crew/background/{id}/enable"],
  ["POST", "/api/crew/background/{id}/run-now"],
  ["POST", "/api/crew/background/{id}/update"],
  ["POST", "/api/crew/guard/targets/add"],
  ["POST", "/api/crew/guard/targets/{id}/remove"],
  ["POST", "/api/crew/lead/{thread_id}/close"],
  ["POST", "/api/crew/escapes/mark"],
  ["POST", "/api/crew/escapes/{id}/confirm"],
  ["POST", "/api/crew/escapes/{id}/dismiss"],
  ["POST", "/api/crew/escapes/{id}/gap"],
  ["POST", "/api/crew/escapes/{id}/check"],
  ["POST", "/api/crew/escapes/{id}/check/accept"],
  ["POST", "/api/crew/escapes/{id}/check/approve"],
  ["POST", "/api/crew/escapes/{id}/check/retry"],
  ["POST", "/api/crew/escapes/{id}/check/withdraw"],
  ["POST", "/api/crew/flow/findings/{id}/dismiss"],
  ["POST", "/api/crew/flow/messages/send"],
  ["POST", "/api/crew/flow/tasks/{id}/artifacts/prune"],
  // Crew lessons (docs/crew-lessons.md): every write is Person-class; the two reads are Local.
  ["POST", "/api/crew/lessons"],
  ["PATCH", "/api/crew/lessons/{id}"],
  ["DELETE", "/api/crew/lessons/{id}"],
  ["POST", "/api/crew/lessons/{id}/disable"],
  ["POST", "/api/crew/lessons/{id}/enable"],
  ["POST", "/api/crew/lessons/{id}/undo"],
  ["POST", "/api/crew/lessons/{id}/promote"],
  ["POST", "/api/crew/lessons/{id}/demote"],
  ["PUT", "/api/crew/lessons/settings"],
  // Crew skill proposals (docs/crew-lessons.md, KC9): both writes are Person-class; the read is Local.
  ["POST", "/api/crew/skill-proposals/{id}/approve"],
  ["POST", "/api/crew/skill-proposals/{id}/dismiss"],
  // Crew reviewable project rule proposals (#4578): all four writes are Person-class; the read is Local.
  ["POST", "/api/crew/projects/{id}/rule-proposals"],
  ["POST", "/api/crew/projects/{id}/rule-proposals/{proposal_id}/approve"],
  ["POST", "/api/crew/projects/{id}/rule-proposals/{proposal_id}/reject"],
  ["POST", "/api/crew/projects/{id}/rule-proposals/{proposal_id}/disable"],
  ["POST", "/api/crew/projects/{id}/pinned-ref/confirm"],
  ["POST", "/api/crew/projects/{id}/pinned-ref/reset"],
  ["POST", "/api/crew/projects/{id}/window-capacity/pause"],
  ["POST", "/api/crew/projects/{id}/worker-provider/set"],
  ["PUT", "/api/crew/settings"],
  ["POST", "/api/crew/projects/{id}/always-on/observations/{obs_id}/dismiss"],
  ["POST", "/api/crew/projects/{id}/routines"],
  ["POST", "/api/crew/projects/{id}/routines/{routine_id}/approve"],
  ["POST", "/api/crew/projects/{id}/routines/{routine_id}/link"],
  ["DELETE", "/api/crew/projects/{id}/routines/{routine_id}"],
  ["DELETE", "/api/crew/projects/{id}/workflows/{workflow_id}"],
  ["POST", "/api/crew/projects/{id}/workflow-changes/preview"],
  ["POST", "/api/crew/projects/{id}/workflow-changes/{proposal_id}/apply"],
  ["POST", "/api/crew/projects/{id}/workflow-changes/{proposal_id}/reject"],
  ["POST", "/api/crew/projects/{id}/workflow-changes/{proposal_id}/undo"],
  ["POST", "/api/crew/projects/{id}/maintenance/features"],
  ["POST", "/api/crew/projects/{id}/maintenance/features/{feature_id}/watcher"],
  ["POST", "/api/crew/projects/{id}/maintenance/features/{feature_id}/repair"],
  ["POST", "/api/crew/projects/{id}/maintenance/watcher"],
  ["POST", "/api/crew/projects/{id}/maintenance/design-frames"],
  ["PUT", "/api/crew/projects/{id}/maintenance/policy"],
  ["POST", "/api/crew/projects/{id}/maintenance/pause"],
  ["POST", "/api/crew/projects/{id}/maintenance/revoke"],
  ["POST", "/api/crew/projects/{id}/maintenance/trigger"],
  ["POST", "/api/crew/projects/{id}/continuity/policy"],
  ["POST", "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/resume"],
  ["POST", "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/abandon"],
  ["DELETE", "/api/crew/projects/{id}/continuity/holds/{hold_id}"],
  ["POST", "/api/crew/projects/{id}/reality"],
  ["POST", "/api/crew/projects/{id}/reality/{run_id}/bind"],
  ["POST", "/api/crew/projects/{id}/reality/{run_id}/complexity"],
  ["POST", "/api/crew/projects/{id}/reality/{run_id}/import"],
  ["POST", "/api/crew/projects/{id}/reality/{run_id}/cancel"],
  ["POST", "/api/crew/projects/{id}/workspaces/grants"],
  ["DELETE", "/api/crew/projects/{id}/workspaces/grants/{grant_id}"],
  ["POST", "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover"],
  ["POST", "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover/heartbeat"],
  ["DELETE", "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover"],
  ["DELETE", "/api/crew/projects/{id}/workspaces/{workspace_id}"],
  ["PUT", "/api/crew/settings/default-roster/bots/{bot_id}/selection"],
  ["DELETE", "/api/crew/settings/default-roster/bots/{bot_id}/selection"],
  ["POST", "/api/crew/projects/{id}/decisions"],
  ["POST", "/api/crew/projects/{id}/decisions/{decision_id}/supersede"],
  ["POST", "/api/crew/projects/{id}/decisions/{decision_id}/evidence"],
  ["POST", "/api/crew/projects/{id}/decisions/{decision_id}/intent-debug"],
  ["DELETE", "/api/crew/projects/{id}/decisions/{decision_id}"],
  ["POST", "/api/crew/projects/{id}/counterexamples/scenarios"],
  ["POST", "/api/crew/projects/{id}/counterexamples/retention"],
  ["POST", "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/revise"],
  ["POST", "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/accept"],
  ["POST", "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/retire"],
  ["POST", "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/run"],
  ["DELETE", "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}"],
  ["POST", "/api/crew/projects/{id}/counterexamples/runs/{run}/cancel"],
  ["DELETE", "/api/crew/projects/{id}/counterexamples/runs/{run}"],
  ["POST", "/api/crew/projects/{id}/counterexamples/findings/{finding}/assign"],
  ["POST", "/api/crew/projects/{id}/counterexamples/findings/{finding}/verify"],
  ["POST", "/api/crew/projects/{id}/counterexamples/findings/{finding}/dismiss"],
  ["DELETE", "/api/crew/projects/{id}/counterexamples/findings/{finding}"],
  ["POST", "/api/crew/projects/{id}/counterexamples/comparisons"],
  ["POST", "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/decide"],
  ["POST", "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/cancel"],
  ["DELETE", "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}"],
  ["POST", "/api/crew/projects/{id}/counterexamples/immunity/rules/{rule_id}/decide"],
  ["POST", "/api/crew/projects/{id}/counterexamples/immunity/evaluate"],
  ["PUT", "/api/crew/projects/{id}/futures"],
  ["POST", "/api/crew/projects/{id}/futures/preview"],
  ["POST", "/api/crew/projects/{id}/futures/rehearsal"],
  ["POST", "/api/crew/projects/{id}/futures/{experiment}/start"],
  ["POST", "/api/crew/projects/{id}/futures/{experiment}/decide"],
  ["POST", "/api/crew/projects/{id}/futures/{experiment}/cancel"],
  ["DELETE", "/api/crew/projects/{id}/futures/{experiment}"],
  ["POST", "/api/crew/projects/{id}/time-machine/replay"],
  ["PUT", "/api/crew/projects/{id}/profile"],
  ["DELETE", "/api/crew/projects/{id}/profile"],
  ["PUT", "/api/crew/projects/{project_id}/bots/{bot_id}/selection"],
  ["DELETE", "/api/crew/projects/{project_id}/bots/{bot_id}/selection"],
  ["POST", "/api/crew/projects/{id}/profile/probe"],
  ["POST", "/api/crew/threads/{id}/channel/post"],
  ["POST", "/api/crew/threads/{id}/bots/{bot_id}/messages"],
  ["PATCH", "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}"],
  ["DELETE", "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}"],
  ["POST", "/api/crew/threads/{id}/bots/{bot_id}/stop"],
  ["POST", "/api/crew/threads/{id}/goal"],
  ["POST", "/api/crew/threads/{id}/goal/start"],
  ["POST", "/api/crew/threads/{id}/session/deliverables"],
  ["POST", "/api/crew/threads/{id}/session/deliverables/remove"],
  ["POST", "/api/crew/threads/{id}/stop-all"],
  ["PUT", "/api/crew/threads/{id}/comms-mode"],
  ["POST", "/api/crew/flow/tasks/{id}/lanes"],
  ["POST", "/api/crew/flow/tasks/{id}/lanes/cancel"],
  ["POST", "/api/crew/review/{task_id}/consent"],
  ["POST", "/api/crew/review/{task_id}/remove-lane"],
  ["POST", "/api/crew/settings/engine-tiers/save"],
  ["POST", "/api/crew/tasks"],
  ["POST", "/api/crew/tasks/{id}/cancel"],
  ["POST", "/api/crew/tasks/{id}/checks"],
  ["POST", "/api/crew/tasks/{id}/checks/{check}/decide"],
  ["POST", "/api/crew/tasks/{id}/merge"],
  ["POST", "/api/crew/tasks/{id}/prove-head"],
  ["POST", "/api/crew/tasks/{id}/rerun-checks"],
  ["POST", "/api/crew/tasks/{id}/retry-elsewhere"],
  ["POST", "/api/crew/tasks/{id}/reassign"],
  ["POST", "/api/crew/needs-you/answer"],
  // Engines, updates, workspace and the shell.
  ["POST", "/api/acp/registry/{id}"],
  ["DELETE", "/api/acp/registry/{id}"],
  ["POST", "/api/acp/registry/{id}/update"],
  ["POST", "/api/acp/registry/{id}/auth/login"],
  ["POST", "/api/acp/registry/{id}/auth/logout"],
  ["POST", "/api/acp/registry/{id}/providers/set"],
  ["POST", "/api/acp/registry/{id}/providers/disable"],
  ["DELETE", "/api/devices/agent-access/grant"],
  ["POST", "/api/devices/agent-access/requests/{id}/answer"],
  ["POST", "/api/devices/tools/agent-device/install"],
  ["POST", "/api/devices/{id}/actions"],
  ["POST", "/api/devices/{id}/push"],
  ["POST", "/api/devices/{id}/restart"],
  ["POST", "/api/devices/{id}/shutdown"],
  ["POST", "/api/devices/{id}/start"],
  ["PUT", "/api/devices/agent-access"],
  ["PUT", "/api/devices/agent-access/grant/paused"],
  ["PUT", "/api/devices/{id}/tools"],
  ["POST", "/api/engine-host/{family}/restart"],
  ["POST", "/api/engine-host/{family}/stop"],
  ["POST", "/api/engines/custom"],
  ["DELETE", "/api/engines/custom/{id}"],
  ["POST", "/api/engines/probe-binary"],
  ["POST", "/api/engines/update-all"],
  ["POST", "/api/engines/{id}/auth/login"],
  ["POST", "/api/engines/{id}/auth/code"],
  ["GET", "/api/engines/{id}/auth/status"],
  ["POST", "/api/engines/{id}/auth/cancel"],
  ["POST", "/api/engines/{id}/auth/logout"],
  ["GET", "/api/engines/{id}/router-token"],
  ["PUT", "/api/engines/{id}/router-token"],
  ["DELETE", "/api/engines/{id}/router-token"],
  ["PUT", "/api/engines/{id}/config"],
  ["POST", "/api/engines/{id}/config/reset"],
  ["POST", "/api/engines/{id}/config/restore"],
  ["POST", "/api/engines/{id}/mcp/{server}/auth/start"],
  ["POST", "/api/engines/{id}/mcp/{server}/auth/callback"],
  ["POST", "/api/engines/{id}/mcp/{server}/reconnect"],
  ["GET", "/api/engines/{id}/reset-credits"],
  ["POST", "/api/engines/{id}/reset-credits/redeem"],
  ["POST", "/api/engines/{id}/install"],
  ["POST", "/api/engines/{id}/install-recommended"],
  ["POST", "/api/engines/{id}/native-sessions/delete"],
  ["POST", "/api/engines/{id}/update"],
  ["PUT", "/api/engines/antigravity/config"],
  ["POST", "/api/engines/antigravity/auth/start"],
  ["POST", "/api/engines/antigravity/auth/submit"],
  ["POST", "/api/engines/antigravity/auth/cancel"],
  ["POST", "/api/engines/antigravity/auth/logout"],
  ["POST", "/api/engines/antigravity/runtime/install"],
  ["DELETE", "/api/engines/antigravity/runtime"],
  ["POST", "/api/engines/{id}/codex-auth/start"],
  ["POST", "/api/engines/{id}/codex-auth/cancel"],
  ["POST", "/api/engines/{id}/codex-auth/logout"],
  ["POST", "/api/engines/{id}/codex-auth/mcp-oauth"],
  ["POST", "/api/engines/{id}/codex-auth/install-managed"],
  ["POST", "/api/shell/actions"],
  ["POST", "/api/ide/handoff"],
  ["POST", "/api/ide/mode"],
  ["POST", "/api/ide/open"],
  ["POST", "/api/updates/app/apply"],
  ["POST", "/api/updates/app/download"],
  ["POST", "/api/updates/apply-all"],
  ["POST", "/api/workspace/rollback"],
  ["POST", "/api/workspace/setup"],
  ["POST", "/api/workspace/update"],
  // Preferences, policy and redaction.
  ["POST", "/api/diagnostics/storage-hygiene/prune"],
  ["POST", "/api/keybindings/reset"],
  ["POST", "/api/policy/rules"],
  ["DELETE", "/api/policy/rules/{id}"],
  ["PUT", "/api/preferences"],
  ["PUT", "/api/projects/{id}/preferences"],
  ["POST", "/api/settings/cursor-auth/cancel"],
  ["POST", "/api/settings/cursor-auth/login"],
  ["POST", "/api/settings/cursor-auth/logout"],
  ["PUT", "/api/settings/engine-credentials/{engine}"],
  ["PUT", "/api/settings/engine-credentials/{engine}/key"],
  ["DELETE", "/api/settings/engine-credentials/{engine}/key"],
  ["POST", "/api/settings/engine-credentials/{engine}/retry"],
  ["PUT", "/api/usage/billing/org/{provider}"],
  ["DELETE", "/api/usage/billing/org/{provider}"],
  ["PUT", "/api/settings/provider-instances/{id}/secrets/{key}"],
  ["PUT", "/api/settings/provider-instances/{id}/endpoint"],
  ["POST", "/api/settings/provider-instances/{id}/rebind"],
  ["PUT", "/api/engines/{id}/behavior"],
  ["DELETE", "/api/engines/{id}/behavior"],
  ["PUT", "/api/projects/{project_id}/behavior/role-defaults/{role}"],
  ["DELETE", "/api/projects/{project_id}/behavior/role-defaults/{role}"],
  ["PUT", "/api/engines/{id}/executable"],
  ["DELETE", "/api/engines/{id}/executable"],
  ["POST", "/api/harness/discover-models"],
  ["POST", "/api/harness/profiles"],
  ["DELETE", "/api/harness/profiles/{id}"],
  ["PUT", "/api/harness/profiles/{id}/secret"],
  ["POST", "/api/harness/profiles/{id}/revoke"],
  ["POST", "/api/harness/profiles/{id}/test"],
  ["PUT", "/api/harness/effective-model"],
  ["DELETE", "/api/settings/provider-instances/{id}/secrets/{key}"],
  ["PUT", "/api/settings/preferences"],
  ["PUT", "/api/settings/forge-identities"],
  ["DELETE", "/api/settings/forge-identities/{id}"],
  ["POST", "/api/settings/reset-app"],
  ["PUT", "/api/settings/secrets/formats/{id}"],
  ["POST", "/api/settings/secrets/patterns"],
  ["GET", "/api/settings/secrets/patterns/{id}"],
  ["DELETE", "/api/settings/secrets/patterns/{id}"],
  ["PUT", "/api/settings/secrets/patterns/{id}"],
  ["PUT", "/api/settings/secrets/projects/{id}"],
  ["PUT", "/api/settings/secrets/surfaces"],
  ["POST", "/api/vault/items"],
  ["PATCH", "/api/vault/items/{id}"],
  ["DELETE", "/api/vault/items/{id}"],
  ["POST", "/api/vault/items/{id}/reveal"],
  // Projects, approvals and questions.
  ["POST", "/api/approvals/{id}/decide"],
  ["GET", "/api/projects/{id}/forge-access"],
  ["PUT", "/api/projects/{id}/forge-access"],
  ["PUT", "/api/projects/{id}/forge-identity"],
  ["POST", "/api/projects/{id}/git/init"],
  ["POST", "/api/projects/{id}/issue-tracker"],
  ["POST", "/api/projects/{id}/publish"],
  ["POST", "/api/projects/{id}/pulls/close"],
  ["PATCH", "/api/projects/{id}/pulls/{number}"],
  ["POST", "/api/projects/{id}/pulls/{number}/action"],
  ["POST", "/api/projects/{id}/pulls/{number}/checks/rerun"],
  ["POST", "/api/projects/{id}/pulls/{number}/comments"],
  ["PATCH", "/api/projects/{id}/pulls/{number}/comments/{comment}"],
  ["POST", "/api/projects/{id}/pulls/{number}/comments/{comment}/react"],
  ["POST", "/api/projects/{id}/pulls/{number}/labels"],
  ["POST", "/api/projects/{id}/pulls/{number}/reviewers"],
  ["POST", "/api/projects/{id}/pulls/{number}/stack"],
  ["POST", "/api/projects/{id}/pulls/{number}/threads/{thread}/resolve"],
  ["POST", "/api/projects/{id}/pulls/{number}/merge"],
  ["POST", "/api/projects/{id}/pulls/{number}/review"],
  ["POST", "/api/projects/{id}/pulls/{number}/viewed"],
  ["POST", "/api/projects/{id}/pulls/{number}/work-items"],
  ["DELETE", "/api/projects/{id}/worktrees/{worktree}"],
  ["POST", "/api/projects/{id}/trust"],
  ["POST", "/api/projects/{id}/workflows/{run}/approve"],
  ["POST", "/api/questions/{id}/answer"],
  ["POST", "/api/questions/{id}/dismiss"],
  // Scheduled tasks.
  ["POST", "/api/tasks"],
  ["PUT", "/api/tasks/{id}"],
  ["POST", "/api/tasks/{id}/enabled"],
  // Terminal sockets: the key travels as a subprotocol, never in the URL.
  ["GET", "/ws/terminal/{thread_id}"],
  ["GET", "/ws/terminal/{thread_id}/{terminal}"],
  // Threads: console, terminals, scripts, files, computer use, pull requests, permission mode, background tasks.
  ["PATCH", "/api/threads/{id}"],
  ["POST", "/api/threads/{id}/background-tasks/{task_id}/stop"],
  ["POST", "/api/threads/{id}/branches"],
  ["POST", "/api/threads/{id}/branches/switch"],
  ["POST", "/api/threads/{id}/computer"],
  ["POST", "/api/threads/{id}/console"],
  ["POST", "/api/threads/{id}/terminals/{terminal}/answer"],
  ["POST", "/api/threads/{id}/diff/unstage"],
  ["POST", "/api/threads/{id}/files/mutate"],
  ["PUT", "/api/threads/{id}/files/content"],
  ["POST", "/api/threads/{id}/pulls/{number}/merge"],
  ["POST", "/api/threads/{id}/pulls/{number}/review"],
  ["POST", "/api/threads/{id}/pulls/{number}/step-watch"],
  ["DELETE", "/api/threads/{id}/pulls/{number}/step-watch"],
  ["POST", "/api/threads/{id}/pulls/{number}/step-watch/review"],
  ["POST", "/api/threads/{id}/scripts"],
  ["DELETE", "/api/threads/{id}/terminals/{terminal}/blocks"],
  ["POST", "/api/threads/{id}/terminals"],
  ["POST", "/api/threads/{id}/vcs/refs"],
  ["POST", "/api/threads/{id}/vcs/refs/switch"],
  ["POST", "/api/threads/{id}/worktree/restore"],
  // Checkout file actions, content edits, external editor reveal/open, staging, and checkout terminals (all enforced Person routes).
  ["POST", "/api/projects/{id}/worktrees/{worktree}/file-actions"],
  ["PUT", "/api/projects/{id}/worktrees/{worktree}/files/content"],
  ["POST", "/api/projects/{id}/worktrees/{worktree}/files/open-outside"],
  ["POST", "/api/projects/{id}/worktrees/{worktree}/stage"],
  ["GET", "/api/projects/{id}/worktrees/{worktree}/terminals"],
  ["POST", "/api/projects/{id}/worktrees/{worktree}/terminals"],
  ["PATCH", "/api/projects/{id}/worktrees/{worktree}/terminals/{terminal}"],
  ["DELETE", "/api/projects/{id}/worktrees/{worktree}/terminals/{terminal}"],
  ["GET", "/api/projects/{id}/worktrees/{worktree}/terminals/{terminal}/scrollback"],
  ["GET", "/ws/projects/{id}/worktrees/{worktree}/terminals/{terminal}"],
  // Field-level routes (`FIELD_LEVEL` in classes.rs): `Local` as a whole, and the service reads the key for part of the body only.
  // Pull checkout: only when the body has `worktree: false`, which switches the project's own checkout. The web sends the key for both.
  ["POST", "/api/projects/{id}/pulls/{number}/checkout"],
  // Runs and AG-UI resume: only when the body raises `permission_mode` (or has a non-empty `resume`).
  ["POST", "/api/threads/{id}/runs"],
  ["POST", "/agui/threads/{id}"],
  // Issue trackers (beta; behind the issues flag).
  ["POST", "/api/issues/trackers/{tracker}/connect"],
  ["POST", "/api/issues/trackers/{tracker}/disconnect"],
  ["POST", "/api/issues/item/create"],
  ["POST", "/api/issues/item/comment"],
  ["POST", "/api/issues/item/react"],
  ["POST", "/api/issues/item/update"],
  ["POST", "/api/issues/item/state"],
  ["POST", "/api/issues/matches/dismiss"],
  ["POST", "/api/issues/matches/undismiss"],
  ["POST", "/api/issues/start-thread"],
  ["POST", "/api/threads/{id}/issue-links"],
  ["POST", "/api/threads/{id}/issue-links/remove"],
  // Browser profiles: a rename is the person's own action; the other profile routes stay Local.
  ["POST", "/api/browser-profiles/{id}/rename"],
  // Execution profiles (docs/execution-profiles-and-library.md, Part 1): every write is Person-class. The reads and `POST /api/profiles/check` are Local.
  ["POST", "/api/profiles"],
  ["PUT", "/api/profiles/default"],
  ["PATCH", "/api/profiles/{id}"],
  ["DELETE", "/api/profiles/{id}"],
  ["PUT", "/api/threads/{id}/profile"],
  ["POST", "/api/crew/profile/apply"],
  // Multi-repository projects (docs/multi-repo.md): the project and thread repository writes.
  ["POST", "/api/projects/{id}/repos/add-folder"],
  ["POST", "/api/projects/{id}/repos/create"],
  ["POST", "/api/projects/{id}/repos/clone"],
  ["POST", "/api/projects/{id}/repos/scan"],
  ["POST", "/api/projects/{id}/repos/{repo_id}/publish"],
  ["POST", "/api/projects/{id}/repos/{repo_id}/trust"],
  ["POST", "/api/projects/{id}/repos/{repo_id}/setup-git"],
  ["POST", "/api/projects/{id}/repos/{repo_id}/remove"],
  ["POST", "/api/projects/{id}/repos/{repo_id}/clone/cancel"],
  ["POST", "/api/projects/{id}/repo-threads"],
  ["POST", "/api/threads/{id}/repos"],
  ["DELETE", "/api/threads/{id}/repos/{repo_id}"],
  ["POST", "/api/projects/{id}/compat"],
  ["POST", "/api/projects/{id}/compat/{matrix_id}/run"],
  ["POST", "/api/projects/{id}/compat/{matrix_id}/update"],
  ["POST", "/api/projects/{id}/compat/{matrix_id}/cancel"],
  ["DELETE", "/api/projects/{id}/compat/{matrix_id}"],
  // Code Mode (docs/code-mode.md): switching an engine's Code Mode changes what the engine may call; cancelling a run is the person's stop.
  ["PUT", "/api/engines/{id}/code-mode"],
  ["POST", "/api/code-runs/{id}/cancel"],
  // The personal library (docs/execution-profiles-and-library.md, Part 2): every write is Person-class, a workflow run included. The reads, the two renders and the export are Local.
  ["POST", "/api/library/workflows"],
  ["PATCH", "/api/library/workflows/{id}"],
  ["DELETE", "/api/library/workflows/{id}"],
  ["POST", "/api/library/workflows/{id}/run"],
  ["POST", "/api/library/prompts"],
  ["PATCH", "/api/library/prompts/{id}"],
  ["DELETE", "/api/library/prompts/{id}"],
  ["POST", "/api/library/env-sets"],
  ["PATCH", "/api/library/env-sets/{id}"],
  ["DELETE", "/api/library/env-sets/{id}"],
  ["POST", "/api/library/env-sets/{id}/apply"],
  ["PUT", "/api/library/env-sets/{id}/keys/{key}"],
  ["DELETE", "/api/library/env-sets/{id}/keys/{key}"],
  ["POST", "/api/library/import"],
  ["POST", "/api/projects/{id}/library/suggestions/copy"],
  // Cursor thread contract (docs/cursor-thread-contract.md): the one-turn override and the engine notice's acknowledgement.
  ["POST", "/api/threads/{id}/send-without-approvals"],
  ["POST", "/api/projects/{project_id}/engines/{engine}/notice/acknowledge"],
  // Transcript import (docs/attachments-transcripts.md): a thread made from an untrusted file. The export (`GET /api/threads/{id}/export`) is Local.
  ["POST", "/api/threads/import"],
  // Transcript attach (docs/attachments-transcripts.md): an untrusted file becomes context for the thread's next message.
  ["POST", "/api/threads/{id}/transcripts"],
  // Snap Shot source (docs/snapshots.md): the window text that reaches the next prompt as untrusted text.
  ["PUT", "/api/attachments/{id}/source"],
  // Session plans influence future prompts. Only the write needs the person key.
  ["POST", "/api/threads/{id}/session-plan"],
  ["POST", "/api/threads/{id}/session-plan/continue"],
  // Context handoff pins carry user-authored constraints into future handoffs.
  ["POST", "/api/threads/{id}/handoff-pin"],
  // Persistent memory: every write, approve, forget and restore is Person-class; reads are Local.
  ["POST", "/api/memory"],
  ["PATCH", "/api/memory/{id}"],
  ["POST", "/api/memory/{id}/approve"],
  ["DELETE", "/api/memory/{id}"],
  ["POST", "/api/memory/{id}/restore"],
  // Local artifact inspection: Person-class because it reads a local file path on this device.
  ["POST", "/api/tools/inspect-artifact"],
  // Private security reviews (migration 127): owner-only local reports; every read and write is Person-class.
  ["POST", "/api/projects/{id}/security-reviews/preview"],
  ["GET", "/api/projects/{id}/security-reviews"],
  ["POST", "/api/projects/{id}/security-reviews"],
  ["GET", "/api/projects/{id}/security-reviews/{report_id}"],
  ["DELETE", "/api/projects/{id}/security-reviews/{report_id}"],
  ["PATCH", "/api/projects/{id}/security-reviews/{report_id}/findings/{finding_id}"],
  // Plugins, Computer Use, and Streaming Voice configuration and grants.
  ["PUT", "/api/plugins/{id}"],
  ["POST", "/api/connected/planner"],
  ["DELETE", "/api/connected/planner"],
  ["PUT", "/api/computer/config"],
  ["PUT", "/api/computer/grants"],
  ["DELETE", "/api/computer/grants/{app_id}"],
  ["POST", "/api/computer/permissions/open"],
  ["POST", "/api/computer/helper/restart"],
  ["PUT", "/api/voice/config"],
  ["PUT", "/api/voice/config/chief"],
  ["POST", "/api/voice/live/audio"],
  ["POST", "/api/voice/live/interrupt"],
  ["POST", "/api/voice/live/mute"],
  ["POST", "/api/voice/live/start"],
  ["POST", "/api/voice/live/start-session"],
  ["POST", "/api/voice/live/stop"],
  ["POST", "/api/voice/live/stop-session"],
  ["POST", "/api/voice/live/transcript"],
  ["POST", "/api/voice/live/tts-pause"],
  ["POST", "/api/voice/live/tts-resume"],
  ["POST", "/api/voice/models/download"],
  ["POST", "/api/voice/preview"],
  ["POST", "/api/voice/refine"],
  ["POST", "/api/voice/start"],
  ["POST", "/api/voice/stop"],
  ["POST", "/api/voice/tts/stop"],
];

/** The service's route pattern as a matcher: each `{name}` is one non-empty path segment. */
function matcher(pattern: string): RegExp {
  const source = pattern
    .split(/\{[^}]+\}/)
    .map((part) => part.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&"))
    .join("[^/]+");
  return new RegExp(`^${source}$`);
}

const COMPILED = PERSON_ROUTES.map(([method, pattern]) => [method, matcher(pattern)] as const);

/** Whether a request to this method and path carries the person key. A query string is not part of the route. */
export function sendsPersonKey(method: string, path: string): boolean {
  const route = path.split("?")[0] ?? path;
  return COMPILED.some(([m, pattern]) => m === method.toUpperCase() && pattern.test(route));
}

/**
 * What the dev server's mock and the unit tests send where there is no desktop shell: a fixed fake key. `__ORBYN_PREVIEWS__` is
 * false in a production build, so this branch and the string are not in the shipped page, which has the shell or no key.
 */
const MOCK_KEY = "mock-person-key";

let cached: string | null = null;

/** Forgets the key, so the next person request asks the shell again (the service restarted, or the key was refused). */
export function forgetPersonKey(): void {
  cached = null;
}

/**
 * Whether this page can send the person key at all: it has the desktop shell's bridge to ask, or it is a dev preview,
 * which sends the fixed key below to the mock. A plain browser tab has neither, so the service answers every enforced
 * `Person` route with `403 desktop_required`. A route that needs a person must not be offered where this is false.
 */
export const canSendPersonKey = (): boolean => typeof bridge()?.invoke === "function" || __ORBYN_PREVIEWS__;

/**
 * The key, from the shell's `person_key` command, or null when this page has no shell (a browser tab) or the shell has no
 * key. Without one the request goes out without the header, and the service answers 403 `desktop_required`.
 */
export async function readPersonKey(): Promise<string | null> {
  if (cached) return cached;
  if (!canSendPersonKey()) return null;
  const invoke = bridge()?.invoke;
  // Keep the compile-time __ORBYN_PREVIEWS__ guard here so production builds strip MOCK_KEY (assert-no-mock.mjs).
  if (typeof invoke !== "function") return __ORBYN_PREVIEWS__ ? MOCK_KEY : null;
  let answer: unknown;
  try {
    answer = await invoke.call(bridge(), "person_key");
  } catch {
    return null;
  }
  if (typeof answer !== "string" || answer === "" || answer.length > 256) return null;
  cached = answer;
  return cached;
}

/** The headers to add to one request: the key for a person route, nothing for any other. */
export async function personKeyHeaders(method: string, path: string): Promise<Record<string, string>> {
  if (!sendsPersonKey(method, path)) return {};
  const key = await readPersonKey();
  return key ? { [PERSON_HEADER]: key } : {};
}

/** The subprotocols a terminal socket opens with: the one the service selects, and the key as `orbyn.person.<key>`. The key is never in the URL. */
export async function personKeyProtocols(): Promise<string[]> {
  const key = await readPersonKey();
  return key ? ["orbyn.v1", `orbyn.person.${key}`] : ["orbyn.v1"];
}
