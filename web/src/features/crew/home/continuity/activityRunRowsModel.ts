// Order 5 S2 PR C: Activity/Return run rows from bounded existing thread reads.
// No new backend: getThreadBots (policy/goal_status/goal) + session view workers (stop_code), plus the
// in-session live human-stop observation. Absent/unknown facts produce no row; nothing is inferred.
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { CrewGoalStatusRead } from "../../../../generated/CrewGoalStatusRead";
import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import { routeHref } from "../../../../product/state/route";

export type ActivityRunKind = "turn-budget" | "fallback" | "stopped" | "goal-pause" | "goal-stop";
export type ActivityRunTone = "warn" | "danger" | "muted";

export interface ActivityRunInput {
  threadId: string;
  threadTitle?: string | null;
  /** Session-view read (bounded); policy/workers come from it. */
  policy: CrewPolicyRead | null;
  goal: CrewGoal | null;
  goalStatus?: CrewGoalStatusRead | null;
  workers: readonly SessionWorker[];
  /** Bot ids observed as human-stopped live in this client (not persisted across reload). */
  liveBotIds?: readonly string[];
}


// Activity/Return sit in features/crew, so they cannot import features/thread's continuityCopy directly
// (feature boundary + cycle). These are the Activity-row subset of the same P0 mapping rules; a later
// refactor can lift the shared helper to features/crew/shared for both surfaces.
type PolicyLike = { effective_policy?: { mode?: string } | null; fallback?: boolean | null; turn_budget?: number | null; saved_policy?: { version?: number | null } | null } | null;
function policyView(policy: PolicyLike): { known: boolean; fallback: boolean; effective: "finite" | "continuous" | "unknown"; turnBudget: number | null; savedVersion: number | null } {
  if (!policy?.effective_policy) return { known: false, fallback: false, effective: "unknown", turnBudget: null, savedVersion: null };
  const fallback = policy.fallback === true;
  const effective = policy.effective_policy.mode === "continuous" && !fallback ? "continuous" : "finite";
  const turnBudget = typeof policy.turn_budget === "number" && Number.isFinite(policy.turn_budget) && policy.turn_budget >= 1 ? Math.round(policy.turn_budget) : null;
  const version = policy.saved_policy?.version;
  return { known: true, fallback, effective, turnBudget, savedVersion: typeof version === "number" ? version : null };
}
const STOP_LABELS: Record<string, { label: string; tone: "warn" | "danger" | "muted" }> = {
  turn_budget: { label: "Stopped · turn budget", tone: "warn" },
  stopped_by_you: { label: "Stopped · Stopped by you", tone: "warn" },
  stopped: { label: "Stopped", tone: "muted" },
  failed: { label: "Failed", tone: "danger" },
  restart_interrupted: { label: "Restart interrupted", tone: "warn" },
  paused_for_owner: { label: "Paused for owner", tone: "warn" },
  wake_ceiling_reached: { label: "Wake ceiling reached", tone: "warn" },
  no_progress_after_corrective_turn: { label: "No progress after corrective turn", tone: "warn" },
  invalid_plan: { label: "Invalid plan", tone: "warn" },
  attempt_budget_exhausted: { label: "Attempt budget exhausted", tone: "warn" },
  stale_wait: { label: "Stale wait", tone: "warn" },
  missing_wake_condition: { label: "Missing wake condition", tone: "warn" },
};
function stopLabelOf(code: string | null | undefined, statusLabel: string | null | undefined, liveHumanStop: boolean): { label: string; tone: "warn" | "danger" | "muted" } {
  if (code && code !== "stopped" && STOP_LABELS[code]) return STOP_LABELS[code];
  if (liveHumanStop || code === "stopped_by_you") return { label: STOP_LABELS.stopped_by_you!.label, tone: "warn" };
  if (code && STOP_LABELS[code]) return STOP_LABELS[code];
  const text = (statusLabel ?? "").trim();
  if (text.startsWith("Failed")) return STOP_LABELS.failed!;
  return STOP_LABELS.stopped!;
}
function goalPauseView(goal: { state?: string | null; summary?: string | null } | null, goalStatus: CrewGoalStatusRead | null): { state: string; pauseReason: string | null; codeLabel: string | null; stopIsHuman: boolean } {
  const state = (goalStatus?.state ?? goal?.state ?? "unknown").trim();
  const code = goalStatus?.pause_code ?? goalStatus?.stop_code ?? null;
  const codeLabel = code ? stopLabelOf(code, null, false).label : null;
  return { state, pauseReason: goal?.summary?.trim() || null, codeLabel, stopIsHuman: goalStatus?.stop_code === "stopped_by_you" };
}

export interface ActivityRunRow {
  id: string;
  kind: ActivityRunKind;
  title: string;
  meta: string;
  href: string;
  tone: ActivityRunTone;
  pill: string;
}

function currentWorker(workers: readonly SessionWorker[]): SessionWorker | null {
  const live = workers.filter((worker) => worker.bot_id !== "chief");
  return live.find((worker) => worker.group === "running") ?? live[0] ?? null;
}

function withThread(meta: string, threadTitle: string | null | undefined): string {
  const title = (threadTitle ?? "").trim();
  return title ? `${meta} · ${title}` : meta;
}

function budgetOf(worker: SessionWorker | null, policy: CrewPolicyRead | null): number | null {
  const fromWorker = worker?.policy?.turn_budget;
  const fromPolicy = policy?.turn_budget;
  return typeof fromWorker === "number" ? fromWorker : typeof fromPolicy === "number" ? fromPolicy : null;
}

/** Build Activity/Return run rows from already-read thread facts; priority: turn budget, fallback, stopped, goal. */
export function buildActivityRunRows(projectId: string, inputs: readonly ActivityRunInput[]): ActivityRunRow[] {
  const rows: ActivityRunRow[] = [];
  const seen = new Set<string>();
  for (const input of inputs) {
    if (!input.threadId || seen.has(input.threadId)) continue;
    seen.add(input.threadId);
    const policy = input.policy;
    const pv = policyView(policy);
    const workers = input.workers;
    const worker = currentWorker(workers);
    const goalStatus: CrewGoalStatusRead | null = input.goalStatus ?? null;
    const goal = input.goal;
    const name = worker?.bot_name?.trim() || "Builder";
    const threadHref = routeHref({ name: "thread", id: input.threadId });
    const liveIds = new Set(input.liveBotIds ?? []);
    const running = worker?.group === "running" || /^(Running|Working)/i.test(worker?.status_label ?? "");
    const pausedAtBudget = Boolean(worker && !running && worker.stop_code === "turn_budget");
    const goalActive = goalStatus?.state === "active" || goal?.state === "active";

    if (pausedAtBudget && worker) {
      const budget = budgetOf(worker, policy);
      const policyChip = !pv.known
        ? "Policy: Unknown"
        : pv.fallback
          ? `Finite fallback · ${budget === null ? "Unknown turns" : `${budget} turns`}`
          : pv.effective === "continuous"
            ? "Continuous · no turn limit"
            : `Finite · ${budget === null ? "Unknown turns" : `${budget} turns`}`;
      rows.push({
        id: `run:${input.threadId}:turn-budget`,
        kind: "turn-budget",
        title: `${name} paused at the turn limit`,
        meta: withThread(["Paused", "Stopped · turn budget", policyChip, goalActive ? "Goal stays Active" : null, "No automatic re-run"].filter(Boolean).join(" · "), input.threadTitle),
        href: threadHref,
        tone: "warn",
        pill: "Paused",
      });
    }
    // Design's fallback row is for a running fallback; a paused-at-budget fallback is covered by the
    // paused row's `Finite fallback · N turns` chip and must not also claim it is running.
    if (pv.fallback && running && !pausedAtBudget) {
      rows.push({
        id: `run:${input.threadId}:fallback`,
        kind: "fallback",
        title: `${name} running as Finite fallback`,
        meta: withThread(`Saved policy version ${pv.savedVersion ?? "?"} not supported · Saved policy kept`, input.threadTitle),
        href: threadHref,
        tone: "warn",
        pill: "Finite fallback",
      });
    }
    if (worker) {
      const observed = worker.stop_code != null || /^(Stopped|Failed)/.test(worker.status_label ?? "");
      const human = worker.stop_code === "stopped_by_you" || (liveIds.has(worker.bot_id) && !running);
      if (observed && !running && !pausedAtBudget) {
        const stop = stopLabelOf(worker.stop_code, worker.status_label, human);
        rows.push({
          id: `run:${input.threadId}:stopped`,
          kind: "stopped",
          title: `${name} stopped`,
          meta: withThread(human
            ? `Stopped · Stopped by you · Stop ended the active run · recorded changes, checks and receipts kept`
            : [stop.label, "recorded changes, checks and receipts kept"].join(" · "), input.threadTitle),
          href: threadHref,
          tone: stop.tone === "danger" ? "danger" : "warn",
          pill: stop.label,
        });
      }
    }
    const goalView = goalPauseView(goal, goalStatus);
    if (goalView.state === "paused" || goalView.state === "stopped") {
      const reason = goalView.pauseReason ?? goalView.codeLabel;
      if (reason) {
        rows.push({
          id: `run:${input.threadId}:goal`,
          kind: goalView.state === "paused" ? "goal-pause" : "goal-stop",
          title: goalView.state === "paused" ? "Goal paused" : "Goal stopped",
          meta: withThread(goalView.codeLabel && goalView.pauseReason ? `${goalView.pauseReason} · ${goalView.codeLabel}` : reason, input.threadTitle),
          href: routeHref({ name: "crew", tab: "activity", repo: projectId, goal: input.threadId }),
          tone: goalView.stopIsHuman ? "warn" : "muted",
          pill: goalView.state === "paused" ? "Paused" : "Stopped",
        });
      }
    }
  }
  const rank: Record<ActivityRunKind, number> = { "turn-budget": 0, fallback: 1, stopped: 2, "goal-pause": 3, "goal-stop": 4 };
  return rows.sort((a, b) => rank[a.kind] - rank[b.kind]);
}

export const ACTIVITY_RUN_LEGEND_LABEL = "Stop label legend (E1/E2)";
export const ACTIVITY_RUN_LEGEND_HEADING = "Stop labels (worker/task) and goal pause reasons";
export const ACTIVITY_RUN_LEGEND_PARTIAL = "Shipped bot stop labels: Stopped · turn budget (worker/task pauses at the budget; goal stays Active; Continue resets task_turns_used), Stopped · repeated failure (E1), Stopped · unacknowledged stall (E1), Stopped · write outcome unknown (E1), and fallback Stopped · stalled (E2, older/unclassified stalls). Stopped · Stopped by you is live copy; after reload a bare Stopped is not distinguishable without a closed cause.";
export const ACTIVITY_RUN_LEGEND_GOAL = "Goal pause reasons are free-text summaries (for example “A worker was stopped. Review its changes before resuming.” or “The lead did not advance the goal after one corrective planning turn…”), with structured codes only where shipped: no_progress_after_corrective_turn, wake_ceiling_reached, paused_for_owner, restart_interrupted, retry_exhausted. Partial / deferred: other goal pause reasons — invalid_plan, attempt budget exhausted, stale_wait, missing_wake_condition, CI waits, worker stopped and restart pauses — render from their free-text summary; no closed code is invented.";
export const ACTIVITY_RUN_LEGEND_PROJECTION = "Design-ahead read projection: policy, effective turn window and structured stop labels are derived from the project profile + run fields; SessionWorker/CrewGoal do not persist them today. No new ledger or table; read-only projection.";
export const ACTIVITY_RUN_LEGEND_ENTRIES: readonly { label: string; note: string }[] = [
  { label: "Stopped · turn budget", note: "Worker/task paused at the turn budget; goal stays Active; Turns 20 of 20 effective window (turns_used + step_count − 1; pauses at step 21); Continue resets task_turns_used for an explicit new 20-turn window; no silent re-run." },
  { label: "Stopped · repeated failure (E1)", note: "Worker stopped after repeated failures; goal stays Active unless paused separately; existing changes are kept." },
  { label: "Stopped · unacknowledged stall (E1)", note: "Worker stopped after an unacknowledged stall; no automatic retry or replacement." },
  { label: "Stopped · write outcome unknown (E1)", note: "Worker stopped with an unknown write outcome; verify the checkout before retrying; nothing is marked verified." },
  { label: "Stopped · stalled (E2 fallback)", note: "Older/unclassified stall; shown only when no E1 label applies." },
  { label: "Goal paused · free-text summary", note: "“A worker was stopped. Review its changes before resuming.” Resume goal only clears the summary and wakes the lead; it does not reset a task’s turn window; Stop goal is final." },
];

/** Maps realistic Activity items (`items[].bots` ids) + the shared live-stop reader; used by CrewActivityTab. */
export function liveBotIdsFromItems(
  items: readonly { threadId: string | null; bots?: readonly { id: string }[] }[],
  isLive: (threadId: string, botId: string) => boolean,
): Record<string, string[]> {
  const next: Record<string, string[]> = {};
  for (const item of items) {
    if (!item.threadId) continue;
    for (const bot of item.bots ?? []) {
      if (isLive(item.threadId, bot.id)) (next[item.threadId] ??= []).push(bot.id);
    }
  }
  return next;
}

