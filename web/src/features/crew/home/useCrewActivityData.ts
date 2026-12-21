import { useCallback, useEffect, useMemo, useState } from "react";
import type { ApiFailure } from "../../../api/client";
import type { Project } from "../../../api/types";
import type { CrewGoal } from "../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { FlowTaskRow } from "../../../generated/FlowTaskRow";
import { toFailure } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { flowApi } from "../flow/live/api";
import type { useFlowCrews } from "../flow/live/useFlow";
import { buildActivityItems, type ActivityItem } from "./crewActivityModel";
import { readPresenceBots } from "./useCrewTeamPresence";

export interface CrewActivityData {
  items: ActivityItem[];
  goals?: Record<string, CrewGoal>;
  flowTasksError: ApiFailure | null;
  unavailable: number;
  loading: boolean;
  hasMore: boolean;
  truncated: boolean;
  loadOlder: () => void;
  reload: (scope?: "all") => void;
}

const THREAD_BATCH = 8;
const CREW_BATCH = 6;
interface TaskSource {
  depth: number;
  refreshFailed?: boolean;
  rows: FlowTaskRow[];
  next: number | null;
  truncated: boolean;
  error?: ApiFailure;
}

async function readPage(crew: string, previous: TaskSource | undefined, signal: AbortSignal): Promise<TaskSource> {
  const offset = previous?.next ?? 0;
  const rows = previous?.rows ?? [];
  try {
    const page = await flowApi.tasks({ crew, filter: "all", q: "", engine: null, offset }, signal);
    if (page.crew !== crew) throw new Error("Unexpected task list owner");
    const next = page.next_offset != null && page.next_offset > offset ? page.next_offset : null;
    return { depth: (previous?.depth ?? 0) + 1, rows: [...rows, ...page.tasks], next, truncated: page.truncated };
  } catch (error) {
    const failure = toFailure(error);
    if ([401, 403, 404].includes(failure.status)) return { depth: 0, rows: [], next: null, truncated: false, error: failure };
    return { depth: previous?.depth ?? 0, rows, next: offset, truncated: previous?.truncated ?? false, error: failure };
  }
}

/** Follow the server's new cursors to the depth the person opened. Never mix two page generations. */
async function refreshPages(crew: string, old: TaskSource, signal: AbortSignal): Promise<TaskSource> {
  let page = await readPage(crew, undefined, signal);
  while (!signal.aborted && !page.error && page.next !== null && page.depth < old.depth) {
    page = await readPage(crew, page, signal);
  }
  if (page.error && (page.error.status === 0 || page.error.status === 429 || page.error.status >= 500)) {
    return { ...old, error: page.error, refreshFailed: true };
  }
  return page;
}

interface Snapshot {
  owner: string;
  flowKey: string;
  key: string;
  tasks: Record<string, TaskSource>;
  bots: Record<string, DelegatedBotSummary[]>;
  goals: Record<string, CrewGoal>;
  unavailable: Set<string>;
  threadCount: number;
}

/** Activity and its badge share this bounded sample. One expansion reads at most six task pages and eight channels. */
export function useCrewActivityData(
  project: Project | null,
  flowCrews: ReturnType<typeof useFlowCrews>,
  bgRead: BackgroundRead | null | undefined,
): CrewActivityData {
  const crewPreview = useConnection((state) => state.crewPreview);
  const threadsMap = useWorkspace((state) => state.threads);
  const threads = useMemo(() => {
    if (!project || !crewPreview) return [];
    return Object.values(threadsMap)
      .filter((t) => t.project_id === project.id && !t.project_removed && !t.scratch && !t.lifecycle?.archived_at &&
        !t.lifecycle?.parent_thread_id && t.lifecycle?.relation !== "subagent")
      .sort((a, b) => (Date.parse(b.updated_at || b.created_at) || 0) - (Date.parse(a.updated_at || a.created_at) || 0));
  }, [project, crewPreview, threadsMap]);
  const crews = flowCrews.data ?? [];
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [request, setRequest] = useState<{ kind: "older" | "retry"; base: Snapshot } | null>(null);
  const [reloadTick, setReloadTick] = useState(0);
  const [loading, setLoading] = useState(false);
  const owner = JSON.stringify([project?.id, crewPreview]);
  const flowKey = JSON.stringify([reloadTick, crews.map((c) => [c.id, c.tasks, c.finished, c.updated_at])]);
  const scope = JSON.stringify([owner, flowKey]);
  const prior = snapshot?.owner === owner ? snapshot : null;
  // Updates to an unopened older thread should not cancel the first batch.
  const depth = prior?.threadCount ?? 0;
  const key = JSON.stringify([scope, threads.slice(0, Math.max(depth, THREAD_BATCH)).map((t) => [t.id, t.updated_at])]);
  const current = prior?.key === key ? prior : null;
  const more = crews.some(({ id }) => {
    const page = prior?.tasks[id];
    return !page || (!page.error && page.next !== null);
  }) || threads.length > depth;

  useEffect(() => {
    if (current && (!request || request.base !== current)) return;
    const controller = new AbortController();
    const { signal } = controller;
    const refreshing = !!prior && !current;
    const base = refreshing ? prior : request?.base === current ? current : null;
    const retry = !refreshing && request?.kind === "retry" && base !== null;
    const tasks = { ...base?.tasks };
    const bots: Snapshot["bots"] = refreshing ? {} : { ...base?.bots };
    const goals: Snapshot["goals"] = refreshing ? {} : { ...base?.goals };
    const unavailable = new Set(refreshing ? [] : base?.unavailable);
    const from = base?.threadCount ?? 0;
    const batch = refreshing ? threads.slice(0, Math.max(THREAD_BATCH, from))
      : retry ? threads.slice(0, from).filter((t) => unavailable.has(t.id)) : threads.slice(from, from + THREAD_BATCH);
    const threadCount = refreshing ? batch.length : retry ? from : from + batch.length;
    const sources = crews.filter(({ id }, index) => {
      const page = tasks[id];
      if (refreshing) return base?.flowKey !== flowKey && (!!page || index < CREW_BATCH);
      if (retry) return !!page?.error;
      return !page || (!page.error && page.next !== null);
    }).sort((a, b) => Number(!!tasks[a.id]) - Number(!!tasks[b.id]));
    if (!refreshing) sources.splice(CREW_BATCH);
    const crewIds = new Set(crews.map(({ id }) => id));
    for (const id of Object.keys(tasks)) if (!crewIds.has(id)) delete tasks[id];
    let index = 0;
    const readSource = async () => {
      while (!signal.aborted && index < sources.length) {
        const { id } = sources[index++]!;
        const previous = tasks[id];
        tasks[id] = previous && (refreshing || previous.refreshFailed)
          ? await refreshPages(id, previous, signal) : await readPage(id, previous, signal);
      }
    };
    setLoading(true);
    void Promise.all([
      readPresenceBots(batch, signal),
      Promise.all(Array.from({ length: Math.min(sources.length, CREW_BATCH) }, readSource)),
    ]).then(([channels]) => {
      if (signal.aborted) return;
      for (const thread of batch) {
        unavailable.delete(thread.id);
        if (channels.unavailable.has(thread.id)) unavailable.add(thread.id);
        if (channels.bots[thread.id]) bots[thread.id] = channels.bots[thread.id]!;
        else delete bots[thread.id];
        const goal = channels.goals[thread.id];
        if (goal) goals[thread.id] = goal;
        else delete goals[thread.id];
      }
      const nextKey = JSON.stringify([scope, threads.slice(0, Math.max(threadCount, THREAD_BATCH)).map((t) => [t.id, t.updated_at])]);
      setSnapshot({ owner, flowKey, key: nextKey, tasks, bots, goals, unavailable, threadCount });
      setLoading(false);
      setRequest(null);
    });
    return () => controller.abort();
    // The source fingerprint excludes unrelated workspace renders and includes the selected project.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, request]);

  const items = useMemo(() => buildActivityItems(
    flowCrews.data?.filter(({ id }) => prior?.tasks[id]),
    bgRead && bgRead.crews.every((crew) => crew.project_id === project?.id) ? bgRead : null, {
    unavailableFlowCrews: new Set(Object.entries(prior?.tasks ?? {}).filter(([, page]) => page.error || prior?.flowKey !== flowKey).map(([id]) => id)),
    flowTasksByCrew: Object.fromEntries(Object.entries(prior?.tasks ?? {}).map(([id, page]) => [id, page.rows])),
    threadBots: Object.fromEntries(threads.map((t) => [t.id, prior?.bots[t.id] ?? []])),
    threadTitles: Object.fromEntries(threads.map((t) => [t.id, t.title])),
    projectName: project?.name,
  }), [flowCrews.data, flowKey, bgRead, prior, threads, project?.id, project?.name]);
  // Use session order, not the completion order of concurrent channel reads.
  const goals = useMemo(() => Object.fromEntries(threads.flatMap(({ id }) => {
    const goal = prior?.goals[id];
    return goal ? [[id, goal] as const] : [];
  })), [prior, threads]);
  const pages = Object.values(prior?.tasks ?? {});
  const failures = pages.filter((page) => page.error);
  // A write or reconnect may have changed a previously healthy page, even when another source failed.
  const reload = useCallback((scope?: "all") => {
    if (scope !== "all" && current && (current.unavailable.size || Object.values(current.tasks).some((page) => page.error))) {
      setRequest({ kind: "retry", base: current });
    } else setReloadTick((value) => value + 1);
    void flowCrews.reload();
  }, [flowCrews, current]);
  return {
    items,
    goals,
    flowTasksError: failures[0]?.error ?? null,
    unavailable: failures.length + (current?.unavailable.size ?? 0),
    truncated: pages.some((page) => page.truncated),
    loading: loading || !current,
    hasMore: more,
    loadOlder: () => { if (current && !loading) setRequest({ kind: "older", base: current }); },
    reload,
  };
}
