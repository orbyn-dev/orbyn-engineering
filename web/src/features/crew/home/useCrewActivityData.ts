import { useCallback, useEffect, useMemo, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { Project } from "../../../api/types";
import type { CrewGoal } from "../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import type { FlowTaskRow } from "../../../generated/FlowTaskRow";
import { toFailure } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { readCrewThreadBotsSafe } from "../bot-faces";
import { flowApi } from "../flow/live/api";
import type { useFlowCrews } from "../flow/live/useFlow";
import { buildActivityItems, type ActivityItem } from "./crewActivityModel";

export interface CrewActivityData {
  items: ActivityItem[];
  goals?: Record<string, CrewGoal>;
  flowTasksError: ApiFailure | null;
  reload: () => void;
}

/**
 * Shared activity loader used by both `CrewHome` (for the Activity tab badge count)
 * and `CrewActivityTab` (for the rendered rows), keeping badge counts and rows in sync
 * without duplicate requests.
 */
export function useCrewActivityData(
  project: Project | null,
  flowCrews: ReturnType<typeof useFlowCrews>,
  bgRead: BackgroundRead | null | undefined,
): CrewActivityData {
  const [flowTasksByCrew, setFlowTasksByCrew] = useState<Record<string, FlowTaskRow[]>>({});
  const [flowTasksError, setFlowTasksError] = useState<ApiFailure | null>(null);
  const [goalSample, setGoalSample] = useState<{ project: string; goals: Record<string, CrewGoal> }>();
  const [threadBots, setThreadBots] = useState<Record<string, DelegatedBotSummary[]>>({});
  const [reloadTick, setReloadTick] = useState(0);

  const crewPreview = useConnection((state) => state.crewPreview);
  const threadsMap = useWorkspace((state) => state.threads);

  const recentParentThreads = useMemo(() => {
    if (!project) return [];
    return Object.values(threadsMap)
      .filter(
        (t) =>
          t.project_id === project.id
          && !t.scratch
          && !t.lifecycle?.archived_at
          && !t.lifecycle?.parent_thread_id,
      )
      .sort(
        (a, b) =>
          (Date.parse(b.updated_at || b.created_at) || 0)
          - (Date.parse(a.updated_at || a.created_at) || 0),
      )
      .slice(0, 8);
  }, [project, threadsMap]);

  const threadTitles = useMemo(
    () => Object.fromEntries(recentParentThreads.map((t) => [t.id, t.title])),
    [recentParentThreads],
  );

  const crewSyncKey = useMemo(
    () =>
      (flowCrews.data ?? [])
        .slice(0, 6)
        .map((c: FlowCrewRow) => `${c.id}:${c.tasks}:${c.finished}:${c.updated_at}`)
        .join(","),
    [flowCrews.data],
  );

  useEffect(() => {
    const crews = (flowCrews.data ?? []).slice(0, 6);
    setFlowTasksError(null);
    if (crews.length === 0) {
      setFlowTasksByCrew({});
      return;
    }
    const controller = new AbortController();
    void (async () => {
      const next: Record<string, FlowTaskRow[]> = {};
      let firstError: ApiFailure | null = null;
      await Promise.all(
        crews.map(async (crew) => {
          try {
            const page = await flowApi.tasks(
              { crew: crew.id, filter: "all", q: "", engine: null, offset: 0 },
              controller.signal,
            );
            if (!controller.signal.aborted) next[crew.id] = page.tasks;
          } catch (error) {
            if (controller.signal.aborted) return;
            if (error instanceof ApiFailure && (error.status === 404 || error.code === "not_found")) return;
            firstError ??= toFailure(error);
          }
        }),
      );
      if (!controller.signal.aborted) {
        setFlowTasksByCrew(next);
        setFlowTasksError(firstError);
      }
    })();
    return () => controller.abort();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [crewSyncKey, reloadTick]);

  const parentThreadKey = useMemo(
    () => recentParentThreads.map((t) => `${t.id}:${t.updated_at}`).join(","),
    [recentParentThreads],
  );

  useEffect(() => {
    if (!crewPreview || recentParentThreads.length === 0) {
      setThreadBots({});
      setGoalSample(undefined);
      return;
    }
    const controller = new AbortController();
    void (async () => {
      const next: Record<string, DelegatedBotSummary[]> = {};
      const goals: Record<string, CrewGoal> = {};
      for (const thread of recentParentThreads) {
        if (controller.signal.aborted) return;
        const result = await readCrewThreadBotsSafe(thread.id, controller.signal);
        if (controller.signal.aborted) return;
        if (result.status === "not_found") break;
        if (result.status === "ok") {
          next[thread.id] = result.data.bots;
          if (result.data.goal) goals[thread.id] = result.data.goal;
        }
      }
      if (!controller.signal.aborted) {
        setThreadBots(next);
        if (project) setGoalSample({ project: project.id, goals });
      }
    })();
    return () => controller.abort();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [crewPreview, parentThreadKey, reloadTick]);

  const items = useMemo(
    () => buildActivityItems(flowCrews.data, bgRead, { flowTasksByCrew, threadBots, threadTitles }),
    [flowCrews.data, bgRead, flowTasksByCrew, threadBots, threadTitles],
  );

  const reload = useCallback(() => {
    setFlowTasksError(null);
    setReloadTick((tick) => tick + 1);
    void flowCrews.reload();
  }, [flowCrews]);

  const goals = crewPreview && goalSample && goalSample.project === project?.id ? goalSample.goals : undefined;
  return { items, goals, flowTasksError, reload };
}
