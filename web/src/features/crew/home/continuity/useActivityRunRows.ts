import { useEffect, useMemo, useRef, useState } from "react";
import { request } from "../../../../api/client";
import { getThreadBots } from "../crewChannelApi";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { ThreadBotsResponse } from "../../../../generated/ThreadBotsResponse";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { buildActivityRunRows, type ActivityRunRow } from "./activityRunRowsModel";

const MAX_RUN_THREADS = 4;

function readSession(threadId: string, signal: AbortSignal): Promise<ThreadSessionView> {
  return request<ThreadSessionView>("GET", `/api/crew/threads/${encodeURIComponent(threadId)}/session`, undefined, signal, { share: true, fresh: true });
}

/** Bounded S2 run rows for Activity/Return: at most four recent thread reads (existing endpoints only). */
export function useActivityRunRows(projectId: string | null | undefined, threadIds: readonly string[], titles: Readonly<Record<string, string>> | undefined, liveBotIds: Readonly<Record<string, readonly string[]>> | undefined, goals: Readonly<Record<string, CrewGoal>> | undefined, enabled: boolean): ActivityRunRow[] {
  const ids = useMemo(() => [...new Set(threadIds.filter(Boolean))].slice(0, MAX_RUN_THREADS), [threadIds]);
  const idsKey = ids.join("|");
  const hasIds = ids.length > 0;
  const [rows, setRows] = useState<ActivityRunRow[]>([]);
  // Goals arrive from the memoized Activity snapshot; keep them in a ref so a fresh object identity
  // cannot retrigger the read loop (the rows state would otherwise re-render indefinitely).
  const goalsRef = useRef(goals);
  goalsRef.current = goals;
  const titlesRef = useRef(titles);
  titlesRef.current = titles;
  const liveRef = useRef(liveBotIds);
  liveRef.current = liveBotIds;
  const liveKey = Object.entries(liveBotIds ?? {}).map(([threadId, ids]) => threadId + ":" + ids.join(",")).sort().join("|");
  const titlesKey = Object.entries(titles ?? {}).map(([threadId, title]) => threadId + ":" + title).sort().join("|");
  useEffect(() => {
    if (!enabled || !projectId || !hasIds) {
      setRows((previous) => (previous.length === 0 ? previous : []));
      return;
    }
    const abort = new AbortController();
    let cancelled = false;
    const target = idsKey.split("|").filter(Boolean);
    void Promise.all(target.map(async (threadId) => {
      // Bounded parallel reads for the same ≤4 threads: session view + existing bots read
      // (goal_status/policy/goal fallback). A failed bots read falls back to session-only.
      const [sessionRead, botsRead] = await Promise.allSettled([
        readSession(threadId, abort.signal),
        getThreadBots(threadId, abort.signal),
      ]);
      if (sessionRead.status !== "fulfilled") return null;
      const bots: ThreadBotsResponse | null = botsRead.status === "fulfilled" ? botsRead.value : null;
      return { threadId, session: sessionRead.value, bots };
    })).then((results) => {
      if (cancelled || abort.signal.aborted) return;
      setRows(buildActivityRunRows(projectId, results.filter((entry): entry is NonNullable<typeof entry> => entry !== null).map(({ threadId, session, bots }) => ({
        threadId,
        threadTitle: titlesRef.current?.[threadId] ?? null,
        policy: session.policy ?? bots?.policy ?? null,
        goal: goalsRef.current?.[threadId] ?? bots?.goal ?? null,
        goalStatus: bots?.goal_status ?? null,
        workers: session.workers ?? [],
        liveBotIds: liveRef.current?.[threadId] ?? [],
      }))));
    });
    return () => { cancelled = true; abort.abort(); };
  }, [projectId, enabled, idsKey, hasIds, liveKey, titlesKey]);
  return rows;
}
