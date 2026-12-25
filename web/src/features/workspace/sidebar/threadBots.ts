import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { Thread } from "../../../api/types";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import type { BotFaceStyle, BotRole, BotState } from "../../crew";
import { CREW_MENTION_FALLBACK_RE, getBotSessionFocusStore, getCrewShell, loadCrewShell, readPersistedProfilesFallback, useBotSessionFocusedThreadId, useCrewShell, type CrewShell } from "../crewShell";
import type { ThreadSections } from "./groups";
import {
  mapWireBotRole,
  mapWireBotSessionState,
  mapWireBotShape,
  mapWireDelegatedBot as mapWireDelegatedBotBase,
  type DelegatedBotSummary,
} from "./wireBots";

export {
  mapWireBotRole,
  mapWireBotSessionState,
  mapWireBotShape,
  type DelegatedBotSummary,
};

export const mapWireDelegatedBot = (
  parentThreadId: string,
  wire: Parameters<typeof mapWireDelegatedBotBase>[1],
  crew: Parameters<typeof mapWireDelegatedBotBase>[2] = getCrewShell(),
): DelegatedBotSummary | null => mapWireDelegatedBotBase(parentThreadId, wire, crew);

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

export const getThreadBotsAdapter = (): ThreadBotsAdapter | null => currentAdapter;

function subscribeAdapter(listener: () => void): () => void {
  adapterListeners.add(listener);
  return () => void adapterListeners.delete(listener);
}

const CHIEF_OF_STAFF_PATTERN = /^(?:chief|chief[_\s-]of[_\s-]staff)$/;

export function isChiefOfStaffBot(entry: { role: BotRole; id?: string; name?: string }): boolean {
  if (entry.role === "chief_of_staff") return true;
  const id = entry.id?.trim().toLowerCase() ?? "";
  if (CHIEF_OF_STAFF_PATTERN.test(id)) return true;
  const name = entry.name?.trim().toLowerCase() ?? "";
  return CHIEF_OF_STAFF_PATTERN.test(name);
}

function explicitBotRole(text: string): BotRole | null {
  const normalized = text.toLowerCase().replace(/[_-]+/g, " ");
  if (/\b(?:chief|lead(?:er)?)\b/.test(normalized)) return "chief_of_staff";
  if (/\b(?:review\w*|gate\w*|audit\w*)/.test(normalized)) return "reviewer";
  if (/\b(?:design\w*|ui|ux)\b/.test(normalized)) return "designer";
  if (/\b(?:qa|test\w*|release\w*|verif\w*)/.test(normalized)) return "qa";
  if (/\b(?:research\w*|search\w*|investigat\w*)/.test(normalized)) return "researcher";
  if (/\b(?:build\w*|impl\w*|code\w*)/.test(normalized)) return "builder";
  return null;
}

export function inferBotRole(text: string): BotRole {
  return explicitBotRole(text) ?? "builder";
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

export function isCrewSubagentThread(thread: Thread): boolean {
  const shell = getCrewShell();
  const mention = shell
    ? shell.parseCrewSubagentMention(thread.title)
    : CREW_MENTION_FALLBACK_RE.exec(thread.title.trim())?.[1] ?? null;
  return (
    thread.lifecycle?.relation === "subagent" &&
    Boolean(thread.lifecycle?.parent_thread_id) &&
    mention !== null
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

function attachableParentIdsOf(threads: readonly Thread[]): Set<string> {
  const ids = new Set<string>();
  for (const thread of threads) {
    const life = thread.lifecycle;
    if (!life?.archived_at && life?.relation !== "side" && life?.relation !== "subagent") {
      ids.add(thread.id);
    }
  }
  return ids;
}

export function excludeNestedSubagents(sections: ThreadSections, threads: readonly Thread[]): ThreadSections {
  const knownIds = new Set(threads.map((thread) => thread.id));
  const keep = (thread: Thread) =>
    !isNestedSubagentThread(thread, knownIds) && !isCrewSubagentThread(thread);
  return {
    pinned: sections.pinned.filter(keep),
    active: sections.active.filter(keep),
    working: sections.working.filter(keep),
    snoozed: sections.snoozed.filter(keep),
    settled: sections.settled.filter(keep),
  };
}

const ACTIVE_ROLE_LABELS: Record<BotRole, string> = {
  builder: "Building",
  reviewer: "Reviewing",
  designer: "Designing",
  qa: "Testing",
  researcher: "Researching",
  chief_of_staff: "Coordinating",
  custom: "Working",
};

const activeLabelForRole = (role: BotRole): string => ACTIVE_ROLE_LABELS[role] ?? "Working";

function statusFromThread(thread: Thread, role: BotRole, state: BotState): { label: string; muted: boolean } {
  if (thread.active_run?.state === "admitted") return { label: "Queued", muted: true };
  if (state === "waiting") return { label: "Waiting", muted: false };
  if (state === "failed") return { label: "Failed", muted: false };
  if (state === "thinking") return { label: "Thinking", muted: false };
  if (state === "compacting") return { label: "Compacting", muted: false };
  if (state === "working") return { label: activeLabelForRole(role), muted: false };
  if (thread.last_run_state === "completed") return { label: "Done", muted: true };
  if (thread.last_run_state === "cancelled" || thread.last_run_state === "interrupted") {
    return { label: "Stopped", muted: true };
  }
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

const crewMentionMeta = new WeakMap<DelegatedBotSummary, { token: string; explicitRole: BotRole | null }>();

function isNewerSubagent(candidate: Thread, existing: Thread): boolean {
  const aActive = candidate.active_run !== null ? 1 : 0;
  const bActive = existing.active_run !== null ? 1 : 0;
  if (aActive !== bActive) return aActive > bActive;
  return candidate.updated_at > existing.updated_at;
}

function buildSubagentSnapshot(threads: readonly Thread[], shell: CrewShell | null = getCrewShell()): ThreadBotsSnapshot {
  const parentIds = attachableParentIdsOf(threads);
  const byThread = new Map<string, DelegatedBotSummary[]>();
  const crewByKey = new Map<string, { thread: Thread; index: number }>();
  const profiles = shell ? shell.useCrewProfiles.getState() : readPersistedProfilesFallback();
  for (const thread of threads) {
    if (!isNestedSubagentThread(thread, parentIds)) continue;
    const parentId = thread.lifecycle!.parent_thread_id!;
    const projectProfile = profiles?.projects?.[thread.project_id];
    const resolved = shell && profiles?.global
      ? shell.resolveCrewSubagentBot(thread.title, shell.resolveEffectiveRoles(profiles.global, projectProfile))
      : (() => {
          const rawToken = CREW_MENTION_FALLBACK_RE.exec(thread.title.trim())?.[1];
          if (!rawToken) return null;
          const token = rawToken.toLowerCase();
          const roles = (projectProfile && !projectProfile.useGlobalDefaults ? projectProfile.roles : profiles?.global?.roles) ?? [];
          const hit = roles.find((r) => r.id.toLowerCase() === token || r.name.toLowerCase() === token);
          const role = inferBotRole(hit?.role ?? token);
          return { botId: hit?.id ?? token, rawToken, botName: hit?.name ?? rawToken, role, recognized: Boolean(hit), isChief: token === "chief" };
        })();
    if (resolved?.isChief) continue;
    const role = resolved ? resolved.role : inferBotRole(thread.title || thread.skill_profile || "");
    const name = resolved ? resolved.botName : thread.title || role;
    const id = resolved ? resolved.botId : thread.id;
    if (isChiefOfStaffBot({ role, id, name })) continue;
    const state = mapThreadToBotState(thread);
    const status = statusFromThread(thread, role, state);
    const faceStyle: BotFaceStyle = shell && profiles?.global
      ? shell.resolveConfiguredFaceStyle(profiles.global, projectProfile, role, id)
      : (() => {
          const roles = (projectProfile && !projectProfile.useGlobalDefaults ? projectProfile.roles : profiles?.global?.roles) ?? [];
          const hit = roles.find((r) => r.id === id);
          return hit?.faceStyle ?? profiles?.global?.defaultFaceStyle ?? "mochi";
        })();
    const entry: DelegatedBotSummary = {
      id,
      parentThreadId: parentId,
      threadId: thread.id,
      workerThreadId: thread.id,
      role,
      faceStyle,
      name,
      state,
      statusLabel: status.label,
      muted: status.muted,
    };
    if (resolved) {
      crewMentionMeta.set(entry, {
        token: resolved.rawToken.toLowerCase(),
        explicitRole: resolved.recognized ? resolved.role : null,
      });
      const dedupeKey = `${parentId}\0${id.toLowerCase()}`;
      const existing = crewByKey.get(dedupeKey);
      if (existing) {
        if (isNewerSubagent(thread, existing.thread)) {
          byThread.get(parentId)![existing.index] = entry;
          crewByKey.set(dedupeKey, { thread, index: existing.index });
        }
        continue;
      }
      const list = byThread.get(parentId) ?? [];
      crewByKey.set(dedupeKey, { thread, index: list.length });
      list.push(entry);
      byThread.set(parentId, list);
      continue;
    }
    const list = byThread.get(parentId);
    if (list) list.push(entry);
    else byThread.set(parentId, [entry]);
  }
  return { byThread, unconfiguredProjects: EMPTY_SET };
}

const MAX_LIVE_BOT_THREADS = 12;
const LIVE_BOT_READ_CONCURRENCY = 4;

function selectCandidateParentThreads(threads: readonly Thread[], parentIds: ReadonlySet<string>): Thread[] {
  const candidates = threads.filter((t) => parentIds.has(t.id));
  candidates.sort((a, b) => {
    const aActive = a.active_run !== null ? 1 : 0;
    const bActive = b.active_run !== null ? 1 : 0;
    if (aActive !== bActive) return bActive - aActive;
    const aTime = Date.parse(a.updated_at) || 0;
    const bTime = Date.parse(b.updated_at) || 0;
    if (aTime !== bTime) return bTime - aTime;
    return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
  });
  return candidates.slice(0, MAX_LIVE_BOT_THREADS);
}

async function readLiveThreadBots(
  candidates: readonly Thread[],
  signal: AbortSignal,
): Promise<Map<string, ThreadBotsResponse>> {
  const responses = new Map<string, ThreadBotsResponse>();
  if (candidates.length === 0 || signal.aborted) return responses;
  const readThreadBots = (getCrewShell() ?? (await loadCrewShell()))?.readCrewThreadBotsSafe;
  if (!readThreadBots || signal.aborted) return responses;

  let cursor = 0;
  const workerCount = Math.min(LIVE_BOT_READ_CONCURRENCY, candidates.length);
  const workers = Array.from({ length: workerCount }, async () => {
    while (!signal.aborted) {
      const index = cursor++;
      if (index >= candidates.length) return;
      const candidate = candidates[index]!;
      const result = await readThreadBots(candidate.id, signal);
      if (signal.aborted) return;
      if (result.status === "ok") responses.set(candidate.id, result.data);
    }
  });
  await Promise.all(workers);
  return responses;
}

function entryThreadIds(entry: DelegatedBotSummary, parentId: string): string[] {
  const ids: string[] = [];
  if (entry.threadId && entry.threadId !== parentId) ids.push(entry.threadId);
  if (entry.workerThreadId && entry.workerThreadId !== parentId) ids.push(entry.workerThreadId);
  return ids;
}

function appendUniqueBot(
  byThread: Map<string, DelegatedBotSummary[]>,
  parentId: string,
  entry: DelegatedBotSummary,
): void {
  if (isChiefOfStaffBot(entry)) return;
  const list = byThread.get(parentId);
  if (!list) {
    byThread.set(parentId, [entry]);
    return;
  }
  if (list.some((b) => b.id === entry.id)) return;
  const incoming = entryThreadIds(entry, parentId);
  if (incoming.length > 0 && list.some((b) => entryThreadIds(b, parentId).some((id) => incoming.includes(id)))) return;
  list.push(entry);
}

function appendFlowCrewBots(
  byThread: Map<string, DelegatedBotSummary[]>,
  crews: readonly FlowCrewRow[],
  byId: ReadonlyMap<string, Thread>,
  parentIds: ReadonlySet<string>,
): void {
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
        appendUniqueBot(byThread, parentId, {
          id: taskId,
          parentThreadId: parentId,
          threadId: taskThreadId,
          role,
          name: workerName || taskTitle || role,
          state: mapped.state,
          statusLabel: label,
          muted: mapped.muted,
        });
      }
    } else if (!byThread.has(crew.id) && parentIds.has(crew.id) && typeof rawTasks === "number" && rawTasks > 0) {
      const active = rawTasks > crew.finished;
      const role = inferBotRole(crew.label);
      appendUniqueBot(byThread, crew.id, {
        id: crew.id,
        parentThreadId: crew.id,
        threadId: crew.id,
        role,
        name: crew.label || role,
        state: active ? "working" : "idle",
        statusLabel: active ? activeLabelForRole(role) : "Idle",
        muted: !active,
      });
    }
  }
}

function isCrewMentionRepresented(item: DelegatedBotSummary, liveItems: readonly DelegatedBotSummary[]): boolean {
  const meta = crewMentionMeta.get(item);
  if (!meta) return false;
  const normalizedName = item.name.trim().toLowerCase();
  return liveItems.some((live) => {
    if (live.id === item.parentThreadId && live.threadId === item.parentThreadId) return false;
    return (
      live.name.trim().toLowerCase() === meta.token ||
      live.name.trim().toLowerCase() === normalizedName ||
      live.id.trim().toLowerCase() === meta.token ||
      (meta.explicitRole !== null && live.role === meta.explicitRole)
    );
  });
}

function mergeSnapshots(
  base: ThreadBotsSnapshot,
  overlay: ThreadBotsSnapshot,
  validParents: ReadonlySet<string>,
): ThreadBotsSnapshot {
  if (overlay.byThread.size === 0 && overlay.unconfiguredProjects.size === 0) return base;
  const merged = new Map<string, DelegatedBotSummary[]>();
  const parentIds = new Set([...base.byThread.keys(), ...overlay.byThread.keys()]);
  for (const parentId of parentIds) {
    if (!validParents.has(parentId)) continue;
    const overlayItems = overlay.byThread.get(parentId) ?? [];
    const baseItems = base.byThread.get(parentId) ?? [];
    const next: DelegatedBotSummary[] = [];
    const seenIds = new Set<string>();
    const seenThreads = new Set<string>();
    for (const [isBase, items] of [[false, overlayItems], [true, baseItems]] as const) {
      const liveItems = isBase && next.length > 0 ? next.slice() : null;
      for (const item of items) {
        if (isChiefOfStaffBot(item) || seenIds.has(item.id.toLowerCase())) continue;
        if (liveItems && isCrewMentionRepresented(item, liveItems)) continue;
        const threads = entryThreadIds(item, parentId);
        if (threads.some((id) => seenThreads.has(id))) continue;
        seenIds.add(item.id.toLowerCase());
        for (const id of threads) seenThreads.add(id);
        next.push(item);
      }
    }
    if (next.length > 0) merged.set(parentId, next);
  }
  return { byThread: merged, unconfiguredProjects: overlay.unconfiguredProjects };
}

export function useSyncFocusedBot(threads: Record<string, Thread>, threadsLoaded: boolean): void {
  const focusedThreadId = useBotSessionFocusedThreadId();
  useEffect(() => {
    if (threadsLoaded && focusedThreadId && !threads[focusedThreadId]) {
      getBotSessionFocusStore().getState().clear();
    }
  }, [threads, threadsLoaded, focusedThreadId]);
}

export function useThreadBots(threads: readonly Thread[], crewPreview: boolean): ThreadBotsSnapshot {
  const revision = useSyncExternalStore(subscribeAdapter, () => adapterRevision, () => adapterRevision);
  const crew = useCrewShell();
  const adapter = getThreadBotsAdapter();
  const threadsRef = useRef(threads);
  threadsRef.current = threads;
  const syncSnapshot = useMemo(() => buildSubagentSnapshot(threads, crew), [threads, crew]);
  const validParents = useMemo(() => attachableParentIdsOf(threads), [threads]);
  const [overlayState, setOverlayState] = useState<{ scopeKey: string; snapshot: ThreadBotsSnapshot } | null>(null);

  const threadsKey = useMemo(() => {
    const parentIds = visibleParentIdsOf(threads);
    const candidateIds = selectCandidateParentThreads(threads, parentIds).map((t) => t.id).join("\0");
    const rows = threads
      .map((t) =>
        [
          t.id, t.project_id, t.title, t.active_run?.state ?? "", t.last_run_state ?? "",
          t.lifecycle?.parent_thread_id ?? "", t.lifecycle?.relation ?? "",
          t.lifecycle?.archived_at ?? "", t.lifecycle?.settled_at ?? "", t.lifecycle?.snoozed_until ?? "",
          t.lifecycle?.limit ? JSON.stringify(t.lifecycle.limit) : "",
        ].join("\0"),
      )
      .join("\n");
    return `${candidateIds}\n---\n${rows}`;
  }, [threads]);
  const crewReady = crew ? 1 : 0;
  const scopeKey = `${revision}:${crewReady}:${crewPreview ? 1 : 0}`;
  const requestKey = `${scopeKey}:${threadsKey}`;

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
          if (!controller.signal.aborted) setOverlayState({ scopeKey, snapshot });
        },
        () => undefined,
      );
      return () => controller.abort();
    }

    const parentIds = visibleParentIdsOf(currentThreads);
    const byId = new Map(currentThreads.map((t) => [t.id, t]));
    const candidates = selectCandidateParentThreads(currentThreads, parentIds);
    void (async () => {
      const shell = getCrewShell() ?? (await loadCrewShell());
      if (controller.signal.aborted) return;
      const [liveResponses, crews] = await Promise.all([
        readLiveThreadBots(candidates, controller.signal),
        shell?.readCrewFlowCrewsSafe ? shell.readCrewFlowCrewsSafe(controller.signal) : Promise.resolve([]),
      ]);
      if (controller.signal.aborted) return;
      const resolvedShell = getCrewShell() ?? shell;
      const byThread = new Map<string, DelegatedBotSummary[]>();
      const unconfiguredProjects = new Set<string>();
      for (const [parentId, resp] of liveResponses) {
        if (resp.state === "setup_gate") {
          const parent = byId.get(parentId);
          if (parent?.project_id) unconfiguredProjects.add(parent.project_id);
        }
        for (const wire of resp.bots) {
          const mapped = mapWireDelegatedBot(parentId, wire, resolvedShell);
          if (mapped) appendUniqueBot(byThread, parentId, mapped);
        }
      }
      appendFlowCrewBots(byThread, crews, byId, parentIds);
      setOverlayState({ scopeKey, snapshot: { byThread, unconfiguredProjects } });
    })().catch(() => undefined);
    return () => controller.abort();
  }, [requestKey, scopeKey, crewPreview, adapter]);

  return useMemo(() => {
    if (!adapter && !crewPreview) return syncSnapshot;
    const overlay = overlayState?.scopeKey === scopeKey ? overlayState.snapshot : EMPTY_SNAPSHOT;
    return mergeSnapshots(syncSnapshot, overlay, validParents);
  }, [adapter, crewPreview, overlayState, scopeKey, syncSnapshot, validParents]);
}

const BOT_PRIORITY: readonly string[] = ["waiting", "failed", "working", "compacting", "thinking", "idle"];

/** Compact delegation summary shown in hover card and accessible details for active Crew bots or specialist roles. */
export function delegatedSubtitle(bots: readonly DelegatedBotSummary[], skillProfile: string | null): string | null {
  const active = bots.filter((bot) => bot.state !== "idle" || bot.statusLabel === "Queued");
  if (active.length > 0) {
    const primary = [...active].sort((a, b) => BOT_PRIORITY.indexOf(a.state) - BOT_PRIORITY.indexOf(b.state))[0]!;
    const suffix = active.length > 1 ? ` +${active.length - 1}` : "";
    return primary.statusLabel ? `${primary.name} · ${primary.statusLabel}${suffix}` : `${primary.name}${suffix}`;
  }
  const specialist = skillProfile?.trim() ?? "";
  return specialist && !/^(?:default|chief|chief[_\s-]of[_\s-]staff)$/i.test(specialist) ? specialist : null;
}
