import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { Thread } from "../../../api/types";
import { readCrewFlowCrewsSafe, useBotSessionFocus, type BotRole, type BotState } from "../../crew";
import type { ThreadSections } from "./groups";

export interface DelegatedBotSummary {
  id: string;
  parentThreadId: string;
  threadId?: string | null;
  role: BotRole;
  name: string;
  state: BotState;
  statusLabel: string;
  muted?: boolean;
}

export interface ThreadBotsSnapshot {
  byThread: ReadonlyMap<string, readonly DelegatedBotSummary[]>;
  unconfiguredProjects: ReadonlySet<string>;
}

export interface ThreadBotsAdapter {
  read(ctx: {
    threads: readonly Thread[];
    crewPreview: boolean;
    signal: AbortSignal;
  }): Promise<ThreadBotsSnapshot> | ThreadBotsSnapshot;
}

const EMPTY_SET: ReadonlySet<string> = new Set();
const EMPTY_MAP: ReadonlyMap<string, readonly DelegatedBotSummary[]> = new Map();
const EMPTY_SNAPSHOT: ThreadBotsSnapshot = { byThread: EMPTY_MAP, unconfiguredProjects: EMPTY_SET };

let currentAdapter: ThreadBotsAdapter | null = null;
let adapterRevision = 0;
const adapterListeners = new Set<() => void>();

export function setThreadBotsAdapter(adapter: ThreadBotsAdapter | null): void {
  currentAdapter = adapter;
  adapterRevision += 1;
  for (const listener of adapterListeners) listener();
}

export function getThreadBotsAdapter(): ThreadBotsAdapter | null {
  return currentAdapter;
}

function subscribeAdapter(listener: () => void): () => void {
  adapterListeners.add(listener);
  return () => {
    adapterListeners.delete(listener);
  };
}

export function inferBotRole(text: string): BotRole {
  const normalized = text.toLowerCase().replace(/[_-]+/g, " ");
  if (/\b(?:chief|lead(?:er)?)\b/.test(normalized)) return "chief_of_staff";
  if (/\b(?:review\w*|gate\w*|audit\w*)/.test(normalized)) return "reviewer";
  if (/\b(?:design\w*|ui|ux)\b/.test(normalized)) return "designer";
  if (/\b(?:qa|test\w*|release\w*|verif\w*)/.test(normalized)) return "qa";
  if (/\b(?:research\w*|search\w*|investigat\w*)/.test(normalized)) return "researcher";
  if (/\b(?:build\w*|impl\w*|code\w*)/.test(normalized)) return "builder";
  return "builder";
}

export function mapThreadToBotState(thread: Thread): BotState {
  const active = thread.active_run;
  if (active) {
    if (active.state === "awaiting_approval") return "waiting";
    if (active.state === "admitted" || active.state === "starting") return "thinking";
    return "working";
  }
  if (thread.lifecycle?.limit) return "waiting";
  if (thread.last_run_state === "failed") return "failed";
  return "idle";
}

const STATE_PRIORITY: readonly BotState[] = ["waiting", "failed", "working", "compacting", "thinking", "idle"];

export function deriveChiefState(thread: Thread, bots: readonly DelegatedBotSummary[]): BotState {
  const own = mapThreadToBotState(thread);
  if (own === "waiting" || own === "failed") return own;
  let bestIndex = STATE_PRIORITY.indexOf(own);
  if (bestIndex < 0) bestIndex = STATE_PRIORITY.length - 1;
  for (const bot of bots) {
    const idx = STATE_PRIORITY.indexOf(bot.state);
    if (idx >= 0 && idx < bestIndex) bestIndex = idx;
  }
  return STATE_PRIORITY[bestIndex] ?? own;
}

export function isNestedSubagentThread(thread: Thread, threadIds: ReadonlySet<string>): boolean {
  const parentId = thread.lifecycle?.parent_thread_id;
  return (
    thread.lifecycle?.relation === "subagent" &&
    Boolean(parentId) &&
    parentId !== thread.id &&
    threadIds.has(parentId!)
  );
}

export function visibleParentIdsOf(threads: readonly Thread[]): Set<string> {
  const ids = new Set<string>();
  for (const thread of threads) {
    const life = thread.lifecycle;
    if (
      !life?.archived_at &&
      !life?.settled_at &&
      !life?.snoozed_until &&
      life?.relation !== "side" &&
      life?.relation !== "subagent"
    ) {
      ids.add(thread.id);
    }
  }
  return ids;
}

export function excludeNestedSubagents(sections: ThreadSections, threads: readonly Thread[]): ThreadSections {
  const parentIds = visibleParentIdsOf(threads);
  const keep = (thread: Thread) => !isNestedSubagentThread(thread, parentIds);
  return {
    pinned: sections.pinned.filter(keep),
    active: sections.active.filter(keep),
    working: sections.working.filter(keep),
    snoozed: sections.snoozed.filter(keep),
    settled: sections.settled.filter(keep),
  };
}

function activeLabelForRole(role: BotRole): string {
  switch (role) {
    case "builder":
      return "Building";
    case "reviewer":
      return "Reviewing";
    case "designer":
      return "Designing";
    case "qa":
      return "Testing";
    case "researcher":
      return "Researching";
    case "chief_of_staff":
      return "Coordinating";
    case "custom":
    default:
      return "Working";
  }
}

function statusFromThread(thread: Thread, role: BotRole, state: BotState): { label: string; muted: boolean } {
  if (thread.active_run?.state === "admitted") return { label: "Queued", muted: true };
  if (state === "waiting") return { label: "Waiting", muted: false };
  if (state === "failed") return { label: "Failed", muted: false };
  if (state === "thinking") return { label: "Thinking", muted: false };
  if (state === "compacting") return { label: "Compacting", muted: false };
  if (state === "working") return { label: activeLabelForRole(role), muted: false };
  return { label: "Idle", muted: true };
}

function mapTaskState(raw: string | undefined): { state: BotState; label: string; muted: boolean } {
  const value = raw?.toLowerCase() ?? "";
  if (value === "waiting" || value === "blocked" || value === "needs_you" || value === "awaiting_approval") {
    return { state: "waiting", label: "Waiting", muted: false };
  }
  if (value === "failed" || value === "error") {
    return { state: "failed", label: "Failed", muted: false };
  }
  if (value === "compacting") {
    return { state: "compacting", label: "Compacting", muted: false };
  }
  if (value === "running" || value === "working" || value === "active" || value === "in_progress") {
    return { state: "working", label: "Working", muted: false };
  }
  if (value === "queued" || value === "admitted") {
    return { state: "thinking", label: "Queued", muted: true };
  }
  if (value === "thinking" || value === "planning" || value === "starting") {
    return { state: "thinking", label: "Thinking", muted: false };
  }
  return { state: "idle", label: "Idle", muted: true };
}

function buildSubagentSnapshot(threads: readonly Thread[]): ThreadBotsSnapshot {
  const parentIds = visibleParentIdsOf(threads);
  const byThread = new Map<string, DelegatedBotSummary[]>();
  for (const thread of threads) {
    if (!isNestedSubagentThread(thread, parentIds)) continue;
    const parentId = thread.lifecycle!.parent_thread_id!;
    const role = inferBotRole(thread.title || thread.skill_profile || "");
    const state = mapThreadToBotState(thread);
    const status = statusFromThread(thread, role, state);
    const entry: DelegatedBotSummary = {
      id: thread.id,
      parentThreadId: parentId,
      threadId: thread.id,
      role,
      name: thread.title || role,
      state,
      statusLabel: status.label,
      muted: status.muted,
    };
    const list = byThread.get(parentId);
    if (list) list.push(entry);
    else byThread.set(parentId, [entry]);
  }
  return { byThread, unconfiguredProjects: EMPTY_SET };
}

function mergeSnapshots(base: ThreadBotsSnapshot, overlay: ThreadBotsSnapshot): ThreadBotsSnapshot {
  if (overlay.byThread.size === 0 && overlay.unconfiguredProjects.size === 0) return base;
  const merged = new Map<string, DelegatedBotSummary[]>();
  for (const [parentId, items] of base.byThread) {
    merged.set(parentId, [...items]);
  }
  for (const [parentId, items] of overlay.byThread) {
    const existing = merged.get(parentId) ?? [];
    const seenIds = new Set(existing.map((b) => b.id));
    const seenThreads = new Set(existing.map((b) => b.threadId).filter((id): id is string => Boolean(id)));
    const next = [...existing];
    for (const item of items) {
      if (seenIds.has(item.id)) continue;
      if (item.threadId && seenThreads.has(item.threadId)) continue;
      seenIds.add(item.id);
      if (item.threadId) seenThreads.add(item.threadId);
      next.push(item);
    }
    merged.set(parentId, next);
  }
  return { byThread: merged, unconfiguredProjects: overlay.unconfiguredProjects };
}

export function useSyncFocusedBot(threads: Record<string, Thread>, threadsLoaded: boolean): void {
  const focusedThreadId = useBotSessionFocus((state) => state.focused?.threadId ?? null);
  useEffect(() => {
    if (threadsLoaded && focusedThreadId && !threads[focusedThreadId]) {
      useBotSessionFocus.getState().clear();
    }
  }, [threads, threadsLoaded, focusedThreadId]);
}

export function useThreadBots(threads: readonly Thread[], crewPreview: boolean): ThreadBotsSnapshot {
  const revision = useSyncExternalStore(
    subscribeAdapter,
    () => adapterRevision,
    () => adapterRevision,
  );
  const adapter = getThreadBotsAdapter();
  const threadsRef = useRef(threads);
  threadsRef.current = threads;
  const syncSnapshot = useMemo(() => buildSubagentSnapshot(threads), [threads]);
  const [overlayState, setOverlayState] = useState<{
    key: string;
    snapshot: ThreadBotsSnapshot;
  } | null>(null);

  const threadsKey = useMemo(
    () =>
      threads
        .map((t) =>
          [
            t.id,
            t.project_id,
            t.title,
            t.updated_at,
            t.active_run?.state ?? "",
            t.last_run_state ?? "",
            t.lifecycle?.parent_thread_id ?? "",
            t.lifecycle?.relation ?? "",
            t.lifecycle?.archived_at ?? "",
            t.lifecycle?.settled_at ?? "",
            t.lifecycle?.snoozed_until ?? "",
            t.lifecycle?.limit ? JSON.stringify(t.lifecycle.limit) : "",
          ].join("\0"),
        )
        .join("\n"),
    [threads],
  );
  const requestKey = `${revision}:${crewPreview ? 1 : 0}:${threadsKey}`;

  useEffect(() => {
    if (!adapter && !crewPreview) {
      setOverlayState(null);
      return;
    }
    const currentThreads = threadsRef.current;
    const controller = new AbortController();
    if (adapter) {
      Promise.resolve(adapter.read({ threads: currentThreads, crewPreview, signal: controller.signal })).then(
        (snapshot) => {
          if (!controller.signal.aborted) setOverlayState({ key: requestKey, snapshot });
        },
        () => undefined,
      );
      return () => controller.abort();
    }

    const parentIds = visibleParentIdsOf(currentThreads);
    const byId = new Map(currentThreads.map((t) => [t.id, t]));
    readCrewFlowCrewsSafe(controller.signal).then(
      (crews) => {
        if (controller.signal.aborted) return;
        const byThread = new Map<string, DelegatedBotSummary[]>();
        for (const crew of crews) {
          const rawTasks = (crew as { tasks?: unknown }).tasks;
          if (Array.isArray(rawTasks)) {
            for (const rawTask of rawTasks) {
              if (!rawTask || typeof rawTask !== "object") continue;
              const task = rawTask as {
                id?: unknown;
                title?: unknown;
                state?: unknown;
                role?: unknown;
                threadId?: unknown;
                worker?: unknown;
              };
              const taskId = typeof task.id === "string" ? task.id : null;
              const taskTitle = typeof task.title === "string" ? task.title : "";
              if (!taskId) continue;
              const taskThreadId = typeof task.threadId === "string" ? task.threadId : null;
              const linked = taskThreadId ? byId.get(taskThreadId) : undefined;
              const parentId =
                linked && isNestedSubagentThread(linked, parentIds)
                  ? linked.lifecycle!.parent_thread_id!
                  : linked && parentIds.has(linked.id)
                    ? linked.id
                    : parentIds.has(crew.id)
                      ? crew.id
                      : null;
              if (!parentId) continue;
              const roleHint =
                (typeof task.role === "string" ? task.role : "") ||
                (typeof task.worker === "string" ? task.worker : "") ||
                taskTitle;
              const role = inferBotRole(roleHint);
              const mapped = mapTaskState(typeof task.state === "string" ? task.state : undefined);
              const label = mapped.state === "working" ? activeLabelForRole(role) : mapped.label;
              const workerName = typeof task.worker === "string" ? task.worker.trim() : "";
              const entry: DelegatedBotSummary = {
                id: taskId,
                parentThreadId: parentId,
                threadId: taskThreadId,
                role,
                name: workerName || taskTitle || role,
                state: mapped.state,
                statusLabel: label,
                muted: mapped.muted,
              };
              const list = byThread.get(parentId);
              if (list) list.push(entry);
              else byThread.set(parentId, [entry]);
            }
          } else if (parentIds.has(crew.id) && typeof rawTasks === "number" && rawTasks > 0) {
            const active = rawTasks > crew.finished;
            const role = inferBotRole(crew.label);
            const entry: DelegatedBotSummary = {
              id: crew.id,
              parentThreadId: crew.id,
              threadId: crew.id,
              role,
              name: crew.label || role,
              state: active ? "working" : "idle",
              statusLabel: active ? activeLabelForRole(role) : "Idle",
              muted: !active,
            };
            byThread.set(crew.id, [entry]);
          }
        }
        setOverlayState({
          key: requestKey,
          snapshot: { byThread, unconfiguredProjects: EMPTY_SET },
        });
      },
      () => undefined,
    );
    return () => controller.abort();
  }, [requestKey, crewPreview, adapter]);

  return useMemo(() => {
    if (!adapter && !crewPreview) return syncSnapshot;
    const overlay = overlayState?.key === requestKey ? overlayState.snapshot : EMPTY_SNAPSHOT;
    return mergeSnapshots(syncSnapshot, overlay);
  }, [adapter, crewPreview, overlayState, requestKey, syncSnapshot]);
}
