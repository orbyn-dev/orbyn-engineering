import { useEffect, useMemo, useRef, useState } from "react";
import type { Thread } from "../../../api/types";
import type { CrewGoal } from "../../../generated/CrewGoal";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import {
  readCrewThreadBotsSafe,
  resolveBotFaceState,
  type BotRole,
  type BotState,
} from "../bot-faces";
import { formatScrubbedError, friendlyBotName, friendlyTaskTitle } from "./crewFormat";

/** One live bot session in one thread, as the Team tab needs it. */
export interface LiveTeamSession {
  threadId: string;
  threadTitle: string;
  botId: string;
  workerThreadId?: string | null;
  botName: string;
  role: BotRole;
  state: BotState;
  label: string;
  updatedAt: string;
}

/** Best live state and the sessions that produced it, grouped by canonical role. */
export interface TeamRolePresence {
  sessions: LiveTeamSession[];
  state: BotState;
  label: string;
}

export type TeamPresenceByRole = Partial<Record<BotRole, TeamRolePresence>>;

const STATE_PRIORITY: readonly BotState[] = [
  "waiting",
  "failed",
  "working",
  "compacting",
  "thinking",
  "idle",
];

const MAX_PRESENCE_THREADS = 12;
const PRESENCE_READ_CONCURRENCY = 4;
const PRESENCE_POLL_MS = 12_000;

export const ROLE_ACTIVE_LABEL: Record<BotRole, string> = {
  chief_of_staff: "Planning",
  builder: "Building app",
  reviewer: "Reviewing diff",
  designer: "Designing UI",
  qa: "Testing flow",
  researcher: "Reading code",
  custom: "Working",
};

export function actionLabelForRole(role: BotRole, state: BotState): string {
  if (state === "waiting") return "Waiting on you";
  if (state === "failed") return "Failed";
  if (state === "compacting") return "Compacting";
  if (state === "thinking" || state === "working") return ROLE_ACTIVE_LABEL[role] ?? "Working";
  return "Idle";
}

export function mapWireBotRole(role: CrewBotRole, botId?: string): BotRole {
  if (botId === "chief" || role === "architect") return "chief_of_staff";
  if (role === "reviewer") return "reviewer";
  if (role === "designer") return "designer";
  if (role === "tester") return "qa";
  if (role === "researcher") return "researcher";
  if (role === "custom") return "custom";
  return "builder";
}

export function bestBotState(states: readonly BotState[]): BotState {
  let best = STATE_PRIORITY.length;
  for (const state of states) {
    const rank = STATE_PRIORITY.indexOf(state);
    if (rank >= 0 && rank < best) best = rank;
  }
  return STATE_PRIORITY[best] ?? "idle";
}

function threadTime(thread: Thread): number {
  return Date.parse(thread.updated_at || thread.created_at) || 0;
}

function botSessionOf(thread: Thread, bot: DelegatedBotSummary): LiveTeamSession | null {
  if (bot.state === "retired") return null;
  const role = mapWireBotRole(bot.role, bot.bot_id);
  const state = resolveBotFaceState(bot);
  // A dormant bot has no session to open unless its last run failed and is worth showing.
  if (bot.state === "dormant" && state !== "failed") return null;
  const trimmed = bot.status_label.trim();
  return {
    threadId: thread.id,
    threadTitle: thread.title,
    botId: bot.bot_id,
    workerThreadId: bot.worker_thread_id,
    botName: bot.bot_name.trim() || role,
    role,
    state,
    label: trimmed || (bot.state === "queued" ? "Queued" : actionLabelForRole(role, state)),
    updatedAt: thread.updated_at || thread.created_at,
  };
}

/**
 * Pure aggregation of thread-level reads into one best presence per canonical role.
 * Each delegated bot contributes the state of its `(thread, bot)` session; a role's
 * sessions are one per thread, ordered by urgency and then recency.
 */
export function buildTeamPresence(
  threads: readonly Thread[],
  botsByThread: Readonly<Record<string, readonly DelegatedBotSummary[]>>,
): TeamPresenceByRole {
  const byRole = new Map<BotRole, Map<string, LiveTeamSession>>();
  const push = (session: LiveTeamSession | null) => {
    if (!session) return;
    let threadsForRole = byRole.get(session.role);
    if (!threadsForRole) {
      threadsForRole = new Map();
      byRole.set(session.role, threadsForRole);
    }
    const current = threadsForRole.get(session.threadId);
    if (!current || STATE_PRIORITY.indexOf(session.state) < STATE_PRIORITY.indexOf(current.state)) {
      threadsForRole.set(session.threadId, session);
    }
  };

  for (const thread of threads) {
    for (const bot of botsByThread[thread.id] ?? []) push(botSessionOf(thread, bot));
  }

  const presence: TeamPresenceByRole = {};
  for (const [role, sessionsByThread] of byRole) {
    const sessions = [...sessionsByThread.values()].sort((a, b) => {
      const rank = STATE_PRIORITY.indexOf(a.state) - STATE_PRIORITY.indexOf(b.state);
      if (rank !== 0) return rank;
      return (Date.parse(b.updatedAt) || 0) - (Date.parse(a.updatedAt) || 0);
    });
    const state = bestBotState(sessions.map((session) => session.state));
    // Keep the queued wording the socket sends instead of collapsing it to Idle.
    const best = sessions[0]!;
    const label =
      state === "idle" && best.label === "Queued" ? "Queued" : actionLabelForRole(role, state);
    presence[role] = { sessions, state, label };
  }
  return presence;
}

export function presenceTaskLine(
  sessions: readonly LiveTeamSession[],
  fallback: string,
): string {
  if (sessions.length === 0) return fallback;
  const first = sessions[0]!;
  const title = friendlyTaskTitle(first.threadTitle, "Untitled thread");
  const suffix = sessions.length > 1 ? ` +${sessions.length - 1} more` : "";
  return `${first.label} · ${title}${suffix}`;
}

function candidateThreads(threadsMap: Readonly<Record<string, Thread>>, projectId: string | null): Thread[] {
  if (!projectId) return [];
  return Object.values(threadsMap)
    .filter(
      (thread) =>
        thread.project_id === projectId &&
        !thread.scratch &&
        !thread.lifecycle?.archived_at &&
        !thread.lifecycle?.settled_at &&
        !thread.lifecycle?.parent_thread_id &&
        thread.lifecycle?.relation !== "subagent",
    )
    .sort((a, b) => {
      const active = Number(Boolean(b.active_run)) - Number(Boolean(a.active_run));
      if (active !== 0) return active;
      return threadTime(b) - threadTime(a);
    })
    .slice(0, MAX_PRESENCE_THREADS);
}

/** A missing channel belongs to that thread. Keep reading the other candidates. */
export async function readPresenceBots(threads: readonly Thread[], signal: AbortSignal) {
  const bots: BotRead = {};
  const goals: Record<string, CrewGoal> = {};
  const unavailable = new Set<string>();
  let cursor = 0;
  const worker = async () => {
    while (!signal.aborted && cursor < threads.length) {
      const thread = threads[cursor++]!;
      const result = await readCrewThreadBotsSafe(thread.id, signal);
      if (signal.aborted) return;
      if (result.status === "ok" && result.data.thread_id === thread.id) {
        const matching = result.data.bots.filter((bot) => bot.thread_id === thread.id);
        bots[thread.id] = matching;
        if (result.data.goal) goals[thread.id] = result.data.goal;
        if (matching.length !== result.data.bots.length) unavailable.add(thread.id);
      } else if (result.status !== "not_found") unavailable.add(thread.id);
    }
  };
  await Promise.all(Array.from({ length: Math.min(PRESENCE_READ_CONCURRENCY, threads.length) }, worker));
  return { bots, goals, unavailable };
}

type BotRead = Record<string, DelegatedBotSummary[]>;
type TeamReactions = Partial<Record<BotRole, { kind: "look-up" | "focus" | "success"; id: string }>>;

/** Only transitions observed across consecutive, connected reads can trigger an expression. */
export function teamReactions(previous: BotRead, next: BotRead): TeamReactions {
  const reactions: TeamReactions = {};
  for (const [thread, bots] of Object.entries(next)) {
    for (const bot of bots) {
      const before = previous[thread]?.find((entry) => entry.bot_id === bot.bot_id);
      if (!before || before.worker_thread_id !== bot.worker_thread_id) continue;
      const role = mapWireBotRole(bot.role, bot.bot_id);
      const task = bot.active_task_id ?? before.active_task_id;
      if (!task) continue;
      const id = JSON.stringify([thread, bot.bot_id, task]);
      const state = resolveBotFaceState(bot);
      if (state === "waiting" && resolveBotFaceState(before) !== "waiting") {
        reactions[role] = { kind: "look-up", id };
      } else if (state === "working" && (before.state !== "executing" || before.active_task_id !== task)) {
        reactions[role] = { kind: "focus", id };
      } else if (bot.state === "dormant" && bot.status_label === "Done" && !bot.last_error
        && !bot.active_task_id && before.active_task_id && ["executing", "compacting"].includes(before.state)) {
        reactions[role] = { kind: "success", id };
      }
    }
  }
  return reactions;
}

/** A result needs a terminal label. An idle or retired session alone proves nothing. */
export function recentTeamResults(threads: readonly Thread[], bots: BotRead) {
  return threads.flatMap((thread) => (bots[thread.id] ?? []).flatMap((bot) => {
    if (bot.state !== "dormant" && bot.state !== "retired") return [];
    const label = bot.status_label.trim();
    if (!["Done", "Stopped", "Failed"].includes(label)) return [];
    const role = mapWireBotRole(bot.role, bot.bot_id);
    return [{
      threadId: thread.id, botId: bot.bot_id, role, workerThreadId: bot.worker_thread_id, name: friendlyBotName(bot.bot_name, role),
      title: friendlyTaskTitle(thread.title, "Untitled thread"), label, updatedAt: thread.updated_at,
      reason: label === "Failed" ? formatScrubbedError(bot.last_error) : null,
    }];
  })).sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt)).slice(0, 5);
}

/** Preserve every bot assignment. The roster intentionally aggregates by role and thread. */
export function workingSessions(threads: readonly Thread[], bots: BotRead) {
  return threads.flatMap((thread) => (bots[thread.id] ?? []).flatMap((bot) => {
    const session = botSessionOf(thread, bot);
    return session && (session.state === "working" || session.state === "thinking" || session.state === "compacting")
      ? [session] : [];
  })).sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt));
}

interface PresenceSnapshot {
  project: string | null;
  bots: BotRead;
  reactions: TeamReactions;
  /** Store the parent timestamp with its read, so a newer parent edit cannot date a stale task. */
  threads: readonly Thread[];
  unavailable: Set<string>;
  reconnecting: boolean;
}

const emptySnapshot: PresenceSnapshot = {
  project: null, bots: {}, reactions: {}, threads: [], unavailable: new Set(), reconnecting: false,
};

export type TeamSnapshot = ReturnType<typeof useCrewTeamPresence>;

/**
 * Reads live delegated-bot state for the selected project and refreshes it while the
 * Team tab is mounted. Falls back silently when Crew preview is off or the backend
 * has no Crew channel for a thread.
 */
export function useCrewTeamPresence(projectId: string | null) {
  const threadsMap = useWorkspace((state) => state.threads);
  const crewPreview = useConnection((state) => state.crewPreview);
  const threads = useMemo(() => candidateThreads(threadsMap, projectId), [threadsMap, projectId]);
  const connection = useConnectionKind();
  const [snapshot, setSnapshot] = useState<PresenceSnapshot>(emptySnapshot);
  const [refresh, setRefresh] = useState(0);
  const previous = useRef<BotRead>({});
  useEffect(() => {
    previous.current = {};
    const clear = () => { previous.current = {}; };
    document.addEventListener("visibilitychange", clear);
    return () => document.removeEventListener("visibilitychange", clear);
  }, [projectId, connection, crewPreview]);

  const threadsKey = useMemo(
    () =>
      threads
        .map(
          (thread) =>
            `${thread.id}:${thread.updated_at}:${thread.active_run?.state ?? ""}:${thread.last_run_state ?? ""}:${thread.lifecycle?.limit ? "1" : "0"}`,
        )
        .join(","),
    [threads],
  );

  useEffect(() => {
    if (!crewPreview || !projectId || threads.length === 0) {
      previous.current = {};
      setSnapshot(emptySnapshot);
      return;
    }
    if (connection) {
      setSnapshot((last) => ({ ...last, reconnecting: true, reactions: {} }));
      return;
    }
    const controller = new AbortController();
    let loading = false;
    const load = async () => {
      if (loading) return;
      loading = true;
      const { bots: next, unavailable } = await readPresenceBots(threads, controller.signal);
      loading = false;
      if (controller.signal.aborted || document.visibilityState === "hidden") return;
      const reactions = teamReactions(previous.current, next);
      previous.current = next;
      setSnapshot((last) => {
        const bots = { ...next };
        const sampled = threads.map((thread) => {
          if (last.project !== projectId || !unavailable.has(thread.id)) return thread;
          const prior = last.bots[thread.id];
          if (prior) bots[thread.id] = prior;
          return last.threads.find((entry) => entry.id === thread.id) ?? thread;
        });
        return { project: projectId, bots, reactions, threads: sampled, unavailable, reconnecting: false };
      });
    };
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "hidden") void load();
    }, PRESENCE_POLL_MS);
    return () => {
      controller.abort();
      window.clearInterval(timer);
    };
    // threads are captured through threadsKey; identity changes every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [crewPreview, projectId, threadsKey, connection, refresh]);

  return useMemo(() => {
    const current = snapshot.project === projectId ? snapshot : emptySnapshot;
    const blocked = connection ?? (current.reconnecting ? "refreshing" : null);
    const visible = current.threads.filter((thread) => threads.some((candidate) => candidate.id === thread.id));
    const live = visible.filter((thread) => !blocked && !current.unavailable.has(thread.id));
    const stale = visible.filter((thread) => blocked || current.unavailable.has(thread.id));
    const pending = crewPreview && threads.length > 0 && current.project === null;
    return {
      presence: buildTeamPresence(live, current.bots),
      sessions: workingSessions(live, current.bots),
      lastActivity: workingSessions(stale, current.bots),
      results: recentTeamResults(visible, current.bots),
      reactions: blocked ? {} as TeamReactions : current.reactions,
      connection: blocked,
      pending,
      unavailable: current.unavailable.size > 0,
      retry: () => setRefresh((n) => n + 1),
    };
  }, [threads, snapshot, projectId, connection, crewPreview]);
}
