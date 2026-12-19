// Order 5 S2 PR C: Activity/Return run rows from bounded existing thread reads.
// No new backend: getThreadBots (policy/goal_status/goal) + session view workers (stop_code), plus the
// in-session live human-stop observation. Absent/unknown facts produce no row; nothing is inferred.
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { CrewGoalStatusRead } from "../../../../generated/CrewGoalStatusRead";
import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import { routeHref } from "../../../../product/state/route";
import type { BotRole } from "../../bot-faces";
import { goalPauseView, policyView, stopLabelOf } from "../../shared/continuityCopy";
import { inferCanonicalBotRole } from "../crewFormat";
import { mapWireBotRole } from "../motion/crewWireRoles";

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


export interface ActivityRunRow {
  id: string;
  kind: ActivityRunKind;
  botRole: BotRole;
  title: string;
  meta: string;
  href: string;
  tone: ActivityRunTone;
  pill: string;
}

function workerBotRole(worker: SessionWorker | null): BotRole {
  if (!worker) return "custom";
  if (worker.role) return mapWireBotRole(worker.role, worker.bot_id);
  return inferCanonicalBotRole(worker.bot_name || worker.bot_id, "custom");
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
    const botRole = workerBotRole(worker);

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
        botRole,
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
        botRole,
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
        const stop = stopLabelOf(worker.stop_code, { statusLabel: worker.status_label, liveHumanStop: human });
        rows.push({
          id: `run:${input.threadId}:stopped`,
          kind: "stopped",
          botRole,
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
          botRole: "chief_of_staff",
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

