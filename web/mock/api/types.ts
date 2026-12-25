import type { EngineStatus, JsonValue, WireThreadEvent } from "../../src/api/types.ts";
import type { ModelInfo } from "../../src/generated/ModelInfo.ts";

export interface MockResponse {
  status: number;
  body?: unknown;
}

export type Scenario =
  | "default"
  /** W3 Round-17 crash-loop held state: t-interrupted is held needs_person after repeated restarts (no automatic resume). */
  | "crew-crash-loop"
  /** Round-27 G13 fallback warning: valid `engine.warning` notice in the invoice turn, or a malformed one. */
  | "crew-fallback"
  | "crew-fallback-malformed"
  /** Round-20 Plan E UI fixtures: K5-a skill inventory, K7-a context attempts, K3-a selection basis, provider compaction rows. */
  | "crew-plan-e"
  /** Round-24 G11 delegated-work completion fixtures: open mix, complete, none, unknown, queued/jobs. */
  | "crew-g11"
  | "crew-g11-complete"
  | "crew-g11-none"
  | "crew-g11-unknown"
  | "crew-g11-queued-jobs"
  | "crew-g11-waiting"
  /** Round-21 K9-a restore-context fixtures: available, pending, applied, cancelled, unavailable, superseded, untrusted. */
  | "crew-restore-context"
  | "crew-restore-context-pending"
  | "crew-restore-context-applied"
  | "crew-restore-context-cancelled"
  | "crew-restore-context-unavailable"
  | "crew-restore-context-superseded"
  | "crew-restore-context-untrusted"
  | "empty"
  | "first-run"
  | "no-skills"
  | "updates-unconfigured"
  /** Round-32 no-channel packaged build: app `unconfigured:true` + exact blocked/error copy; engines/library current. */
  | "update-unavailable"
  /** R31 packaged shape replayed honestly: `unconfigured:false`, error `This build has no update channel.`, blocked `Orbyn is up to date.`. */
  | "update-unavailable-legacy"
  | "remote"
  | "offline"
  | "reference"
  /** The service on another computer, for the rows only macOS shows: "platform-windows", "platform-linux". */
  | `platform-${"windows" | "linux"}`
  /** Two checkouts of one repository (the app and a worktree of it) beside the other projects, so Settings can scope to the project or to one checkout. */
  | "settings-checkouts"
  /** Settings › Keybindings reset frames: "keybindings-reset-moved" has Command palette moved to mod+shift+p, and "keybindings-reset-clash" adds Toggle sidebar moved onto mod+k so a reset clashes. */
  | "keybindings-reset-moved"
  | "keybindings-reset-clash"
  /** The sign-in gate is on, signed out; see `mock/account.ts` for the throwaway accounts. */
  | "account"
  /** Crew Preview on (`crew`, `crew-<state>`): see `mock/crew.ts` for the states. Autopilot approvals: "crew-one-vendor". Autopilot by area: "crew-areas", "crew-areas-tripped", "crew-areas-ceiling-off", "crew-areas-recovering", "crew-areas-criteria-met", "crew-areas-restored", "crew-areas-lowdata", "crew-areas-stale". Guard, classes and routing: "crew-guard", "crew-guard-unknown", "crew-guard-full", "crew-guard-empty", "crew-classes", "crew-classes-invalid", "crew-classes-note", "crew-route-blocked", "crew-route-invalid", "crew-route-none". */
  /** Settings › Crew › Worker provider: "crew-worker-provider-any" starts on Any provider, "crew-worker-provider-fail" refuses the write. Pinned-ref block: "crew-classes-pinned". */
  /** Settings › Crew › Daily digest: "crew-digest-unsaved" has the 17:00 default with no offset yet (it sends nothing), "crew-digest-save-fail" refuses the save. */
  /** Live review fixtures: "crew-review-consent", "crew-review-same", "crew-review-full", "crew-review-remove". Background crews: "crew-background" (the four the designs draw), "crew-background-empty", "crew-background-disk-low" (the same with a run the disk guard refused), "crew-background-reason-unknown" (the same with a stopped run whose reason_code is not known). */
  /** Crew KC2 close of a lead thread: "crew-could-not-stop" is the inbox row and Board card of one task whose worker could not be stopped (kc2-close-lead-could-not-stop); "crew-could-not-stop-and-watch" adds the two watch rows, and "crew-could-not-stop-no-name" serves the same item with no name. */
  /** Crew KC3 Taskboard words (Crew Designs v147): "crew-board-working" is the sample with a retry in Running and checks in Verifying, Needs you empty; "crew-board-needs-kinds" holds one card of each needs-you kind the page gives its own amber sentence. */
  /** Crew KC3 Map words: "crew-map-working" is one lead and four workers — a retry, checks and a plain run read Working (the first two with their why line), and one worker reads Needs you (needs-one-source-working-not-idle). */
  /** Crew needs-you manual check: "crew-manual-check" is the Inbox row of a task held on a check only a person can make (needs-one-source-inbox-manual-check); "crew-manual-check-no-reason" is the same item with no reason of its own. */
  /** Crew needs-you merge gate: "crew-merge-gate-waiting" is the Inbox row of a merge the queue holds for the person's release (needs-one-source-inbox). */
  /** Crew needs-you review wait: "crew-merge-waiting" is the Inbox row of a merge that landed and waits for the person's review (needs-one-source-inbox row 3), with the Review queue's own entry for it; "crew-merge-waiting-broken" is the same merge when the watch found main broken and the crew was not certain of the cause (the queue entry carries `needs_person`). */
  /** Crew KC8 resume: "crew-worker-stopped-twice" is the inbox row of a task whose worker died again after its one resume (kc8-resumed-inbox); "crew-worker-stopped-twice-no-reason" serves the same item with no line. */
  /** Crew KC6 watches (watch-* frames): "crew-background-watch" is the mixed list (Passing, Failing, Could not run, Paused beside a normal crew); "crew-background-watch-passing", "crew-background-watch-failing", "crew-background-watch-still-failing", "crew-background-watch-recovered", "crew-background-watch-paused", "crew-background-watch-could-not-run" and "crew-background-watch-template" each open one watch's page in that state; "crew-background-watch-needsyou" is the inbox with its two watch rows and one background run; "crew-background-watch-needsyou-p-two" is the same with the watch rows in project p-two; "crew-background-run-detail" is one watch whose newest run stopped at its budget, for the background-run-detail frame; "crew-background-watch-refused" holds the seven fixed refusal sentences on its change rows (watch-could-not-start-reasons). */

  /** Escape log, Crew Designs v79: "crew-escapes" (the design’s six rows), "crew-escapes-checks" (the check frames’ escapes), "crew-escapes-limit" (5,000 in all), "crew-escapes-empty", "crew-escapes-low", "crew-escapes-unreadable", "crew-escapes-stale", "crew-escapes-stored" (a person’s stored thresholds). */
  /** Lessons, KC5: "crew-lessons" (five sample lessons, one disabled and one over the cap), "crew-lessons-empty", "crew-lessons-unreadable", "crew-lessons-off" (the repository switch off, every lesson still readable), "crew-lessons-states" (one lesson left out of a brief, one over the five-lesson brief limit, one active confirmed escape and one repository revert), "crew-lessons-add-secret" (the scan refuses an add whose text holds a key), "crew-lessons-add-fails", "crew-lessons-save-fails" and "crew-lessons-delete-fails" (the service fails that write with a 500 of its own). Skill proposals, KC9: "crew-proposals" (one open proposal from the design's three repeated failures), "crew-proposals-none", "crew-proposals-stale" (a source lesson turned off, so Approve is off), "crew-proposals-approved" (the skill exists and its lessons carry it), "crew-proposals-secret" (the scan refuses a text holding a key) and "crew-proposals-approve-fails" (skills-local refuses the write). */
  /** Review capacity and the coverage map, Crew Designs v77: "crew-capacity" (a limit of 8 saved, pausing off, every batch reviewed) and "crew-capacity-save-fails" (every save refused with 403 person_required). */
  /** Reviewer backtest, Crew Designs v23: "crew-backtest" (the estimate and a finished last run), "crew-backtest-report" (the finished run "run-4n"), "crew-backtest-stopped" (the stopped run "run-stopped"), "crew-backtest-kind-none" (a lane whose kind was not recorded), "crew-backtest-budget-none" (one engine has no budget), "crew-backtest-none" (the project never ran a backtest), "crew-backtest-failed" (a failed last run) and "crew-backtest-running" (a stored run in progress). */
  /** Crew Preview on (`crew`, `crew-<state>`): see `mock/crew.ts` for the states. Autopilot approvals: "crew-one-vendor". Autopilot by area: "crew-areas", "crew-areas-tripped", "crew-areas-ceiling-off", "crew-areas-recovering", "crew-areas-criteria-met", "crew-areas-restored", "crew-areas-lowdata", "crew-areas-empty", "crew-areas-stale". Guard, classes and routing: "crew-guard", "crew-guard-unknown", "crew-guard-full", "crew-guard-empty", "crew-classes", "crew-classes-invalid", "crew-classes-note", "crew-route-blocked", "crew-route-invalid", "crew-route-none". */
  /** Code Mode (dev and test stand-in for the service routes, mock/codemode.ts): the first thread with a search, a describe, a finished run, and a paused run with its approval. */
  | "codemode"
  /** Crew inbox questions: "crew-inbox-question" is the Inbox's two question rows, one with its lead thread and one without; every other source is empty. */
  | "crew-inbox-question"
  /** Pass 613 · read-only check evidence.
   * "crew-step-watch-setup", "crew-step-watch-checks-only", "crew-step-watch-conflict", "crew-step-watch-error"
   * "crew-step-watch-waiting", "crew-step-watch-pending", "crew-step-watch-paused", "crew-step-watch-failed"
   * "crew-step-watch-blocked", "crew-step-watch-assigned"
   * "crew-step-watch-secondary", "crew-step-watch-handoff", "crew-step-watch-recovered", "crew-step-watch-stale", "crew-step-watch-limited"
   * "crew-step-watch-offline", "crew-step-watch-degraded", "crew-step-watch-revoked", "crew-step-watch-superseded"
   * "crew-step-watch-closed", "crew-step-watch-stopped", "crew-step-watch-activity", "crew-step-watch-narrow"
   */
  | `crew${"" | `-${string}`}`
  /** The Pull requests page with its rows in every data state, and the variants a screen needs. */
  | "pulls"
  | "pulls-credits-on"
  | "pulls-details-failed"
  | "pulls-rate-limited"
  /** The first details read is answered in full, then the service pauses every detail field (as it does when GitHub's limit is spent) and names when it resumes, so a filter set on the details is already on when the pause comes (press Refresh): "pulls-limited" in ten minutes (pr-tb-filter-rate-limited), "pulls-limited-still" two seconds from every read, so the check at that time finds the limit still on (pr-tb-filter-still-limited). */
  | "pulls-limited"
  | "pulls-limited-still"
  | "pulls-signed-out"
  | "pulls-none"
  /** One row is Ready to merge (#137 approved, checks passing): its hover actions offer Merge. */
  | "pulls-ready"
  | "pulls-resume"
  | "issue-triage"
  | "invoice-session"
  | "invoice-outcome"
  | "invoice-skills"
  | "invoice-receipt"
  | "invoice-plan"
  | "invoice-jump"
  | "pulls-unreachable"
  /** Usage acceptance scenarios: U4 cumulative snapshots + context + pagination, U5 two accounts + deduped import + model switch, U6 parent/worker inclusion + unreconciled overlap. */
  | "usage-u4"
  | "usage-u5"
  | "usage-u6"
  /** Organization reporting connected reconciliation fixture for Usage › Account billing. */
  | "usage-org-billing"
  /** The Usage overview By agent section in its rich state: five named agents + Unattributed, EUR/USD, $0.00 measured zero, Unavailable, unknown/unpriced tokens and coverage notes. */
  | "usage-agents"
  /** The Usage page's Limits tab: Claude Code reads Not reported, Codex reports its windows, and the other providers have no route. */
  | "limits"
  | "limits-claude"
  | "limits-near"
  | "limits-reached"
  | "limits-signedout"
  | "limits-error"
  /** Round-25 R16: durable direct rows for a dispatch failure and a run-admission failure. */
  | "crew-direct-failed-start"
  /** Round-25: GET /api/plugins fails with a service error so the hub/detail error states reproduce. */
  | "plugins-overview-error"
  /** Round-26 G11 dedicated Explain row: Builder w-build context.injection with a delegated_work source. */
  | "crew-explain-delegated-work"
  /** Round-28 synthetic-exact source fixture: two-pane usage counts, 10 plan / 8 shared tasks / 12 jobs, exact worker log. */
  | "crew-exact-source"
  /** Round-26 R16 code adoption: real W10 reason_code rows plus a legacy prefix row and free-form/removed rows. */
  | "crew-direct-failed-start-code"
  | "limits-providers"
  | "limits-antigravity"
  /** Settings › Browser: named profiles (one in use, one with a very long name); "browser-profiles-empty" has none. */
  | "browser-profiles"
  | "browser-profiles-empty"
  /** The first thread on Cursor: the first send answers 409 engine_notice_required, every later one 409 engine_mode_refused (use with #/preview/cursor-thread). */
  | "cursor-thread"
  /** A thread on Kiro, an engine the service says Orbyn cannot gate, for the unmanaged-thread screens: the one mode, the notice and its labels. */
  | "unmanaged-thread"
  /** Transcript import: a project default engine, so the sheet can preview; `transcript-imported` adds a thread made from a file. */
  | "transcript-import"
  | "transcript-import-no-default"
  | "transcript-imported"
  /** Settings → Providers workspace: the six priority harnesses, a limited custom adapter and OpenCode accounts; "providers-deepseek-missing" removes the external dsh executable, "providers-antigravity-behavior" signs Antigravity in, "providers-variant" gives OpenCode's Work account a custom variant, "providers-binding" stores a secret key for the endpoint-binding confirmation and "providers-behavior" saves a valid DeepSeek effort. */
  /** Computer Use consent & history demo with Figma computer approval on `t-approval`. */
  | "computer-consent"
  | "providers"
  | "providers-deepseek-missing"
  | "providers-antigravity-behavior"
  | "providers-variant"
  | "providers-binding"
  | "providers-behavior"
  | "providers-config"
  | "providers-config-conflict"
  | "providers-config-previous"
  | "providers-config-restore-conflict"
  | "providers-config-restore-missing"
  | "providers-config-restore-expired"
  | "providers-config-restore-unreadable"
  | "providers-config-restore-locked"
  | "providers-config-restore-locks-unknown"
  | "providers-codex-ownership"
  | "providers-codex-ownership-readonly"
  | "providers-codex-ownership-fallback"
  | "providers-codex-ownership-isolated"
  | "providers-codex-ownership-stale"
  | "providers-usage-reported"
  | "providers-behavior-stale"
  | "providers-executable-missing"
  | "providers-executable-conflict"
  | "providers-role-defaults"
  | "providers-setup-recovery"
  /** Crew Next-Gen: briefing/routines, compared or proposed Reality runs, feature health and the repair proposal Inbox row. */
  | "crew-nextgen"
  | "crew-nextgen-proposed"
  | "crew-nextgen-receipts"
  | `providers${"" | `-${string}`}`;

export type Subscriber = (event: WireThreadEvent) => void;

export interface Failure {
  path: string;
  method?: string | undefined;
  remaining: number;
  status: number;
  code: string;
  message: string;
  detail?: unknown;
}

export interface MockOptions {
  /** Delay between scripted events. Zero runs them on the next tick. */
  stepMs?: number;
}

export const err = (status: number, code: string, message: string, detail?: unknown): MockResponse => ({
  status,
  body: detail === undefined ? { code, message } : { code, message, detail },
});

const textModel = (id: string, label: string, extra: Partial<ModelInfo> = {}): ModelInfo => ({
  id, label, description: null, is_default: false, custom: false, options: [], ...extra,
});

/** The three engines K58 draws when the dev mock answers: a legacy fallback, a default model and no list. */
export const TEXT_GENERATOR_SAMPLES: { engine: string; name: string; models: ModelInfo[] }[] = [
  { engine: "claude", name: "Claude Code", models: [textModel("haiku-5-5", "Haiku 5.5")] },
  { engine: "codex", name: "Codex", models: [
    textModel("gpt-5.2-mini", "GPT-5.2 mini"),
    textModel("gpt-5.2-codex", "GPT-5.2 Codex"),
    textModel("gpt-5.2-codex-max", "GPT-5.2 Codex Max", { is_default: true }),
    textModel("team-tuned-mini", "team-tuned-mini", { custom: true }),
  ] },
  { engine: "opencode", name: "OpenCode", models: [] },
  // Off in the default list (it is in `disabled_engines`): it lists a model, and none of them is small.
  { engine: "cursor", name: "Cursor", models: [textModel("composer-1", "Composer 1")] },
];

/** The engine's small model, recognised by family name as the service does. */
function smallTextModel(models: ModelInfo[]): string | null {
  for (const family of ["haiku", "luna", "mini", "flash", "small"]) {
    const found = models.find((model) => model.id.toLowerCase().includes(family));
    if (found) return found.id;
  }
  return null;
}

/** What one engine resolves to for one map, and why. */
export function resolveTextModel(engine: string, models: ModelInfo[], map: Record<string, JsonValue>, legacy: JsonValue) {
  const named = typeof map[engine] === "string" && map[engine] !== "" ? String(map[engine]) : null;
  if (named !== null && models.some((model) => model.id === named)) return { chosen: named, resolved: named, reason: "chosen" as const };
  if (typeof legacy === "string" && legacy !== "" && models.some((model) => model.id === legacy)) return { chosen: named, resolved: legacy, reason: "legacy" as const };
  const small = smallTextModel(models);
  if (small !== null) return { chosen: named, resolved: small, reason: "small" as const };
  return { chosen: named, resolved: null, reason: null };
}

export const INSTALLABLE_PROVIDERS: Record<string, { name: string; tier: EngineStatus["tier"]; command: string }> = {
  claude: { name: "Claude Code", tier: "native", command: "curl -fsSL https://claude.ai/install.sh | bash" },
  codex: { name: "Codex", tier: "native", command: "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh" },
  antigravity: { name: "Antigravity", tier: "acp", command: "curl -fsSL https://antigravity.google/cli/install.sh | bash" },
  opencode: { name: "OpenCode", tier: "acp", command: "curl -fsSL https://opencode.ai/install | bash" },
  kiro: { name: "Kiro", tier: "acp", command: "curl -fsSL https://cli.kiro.dev/install | bash" },
  pi: { name: "Pi", tier: "acp", command: "npm install -g --ignore-scripts @earendil-works/pi-coding-agent" },
  fx: { name: "FX", tier: "acp", command: "curl -fsSL https://fx.sh/setup.sh | bash" },
  cursor: { name: "Cursor", tier: "acp", command: "curl -fsSL https://cursor.com/install | bash" },
  gemini: { name: "Gemini CLI", tier: "acp", command: "npm install -g --ignore-scripts @google/gemini-cli" },
  deepseek: { name: "DeepSeek Harness", tier: "acp", command: "npm install -g --ignore-scripts @deepseek-ai/dsh" },
};
