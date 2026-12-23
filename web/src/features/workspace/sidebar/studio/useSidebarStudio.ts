import { useCallback, useMemo } from "react";
import type { Project, Thread } from "../../../../api/types";
import { useLayoutWidth } from "../../../../lib/useLayout";
import { navigate, type Route } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import type { DelegatedBotSummary } from "../threadBots";
import {
  summarizeCrossProjectAttention,
  summarizeProjectsForDock,
  type CrossProjectAttention,
} from "./projectDockModel";

export function attentionTargetRoute(
  attention: CrossProjectAttention,
  crewPreview: boolean,
): Route {
  if (attention.targetProjectId) {
    return attention.targetThreadId
      ? { name: "thread", id: attention.targetThreadId }
      : { name: "project", projectId: attention.targetProjectId };
  }
  if (crewPreview) return { name: "crew", tab: "inbox" };
  return attention.targetThreadId
    ? { name: "thread", id: attention.targetThreadId }
    : { name: "home" };
}

export function useSidebarStudio(params: {
  route: Route;
  projects: readonly Project[];
  allThreads: readonly Thread[];
  threadsById: Record<string, Thread>;
  projectFilter: readonly string[];
  waitingTerminals: ReadonlySet<string>;
  botsByThread: ReadonlyMap<string, readonly DelegatedBotSummary[]>;
  crewPreview: boolean;
}) {
  const {
    route,
    projects,
    allThreads,
    threadsById,
    projectFilter,
    waitingTerminals,
    botsByThread,
    crewPreview,
  } = params;
  const layout = useLayoutWidth();
  const setPrefs = useUi((state) => state.setPrefs);
  const setPalette = useUi((state) => state.setPalette);

  const dockVariant: "rail" | "strip" =
    layout === "phone" || layout === "small" ? "strip" : "rail";

  const dockSummaries = useMemo(
    () =>
      summarizeProjectsForDock(
        projects,
        allThreads,
        waitingTerminals,
        botsByThread,
      ),
    [projects, allThreads, waitingTerminals, botsByThread],
  );

  const focusedProjectId =
    projectFilter.length === 1
      ? projectFilter[0] ?? null
      : route.name === "thread"
        ? threadsById[route.id]?.project_id ?? null
        : route.name === "project"
          ? route.projectId
          : null;

  const crossAttention = useMemo(
    () =>
      summarizeCrossProjectAttention(
        projectFilter.length === 1 ? projectFilter[0] ?? null : null,
        dockSummaries,
        allThreads,
        waitingTerminals,
        botsByThread,
      ),
    [projectFilter, dockSummaries, allThreads, waitingTerminals, botsByThread],
  );

  const onSelectAll = useCallback(
    () => setPrefs({ projectFilter: [] }),
    [setPrefs],
  );

  const onSelectProject = useCallback(
    (projectId: string) =>
      setPrefs({
        projectFilter:
          projectFilter.length === 1 && projectFilter[0] === projectId
            ? []
            : [projectId],
      }),
    [projectFilter, setPrefs],
  );

  const onJumpAttention = useCallback(
    (attention: CrossProjectAttention) => {
      setPrefs({
        projectFilter: attention.targetProjectId ? [attention.targetProjectId] : [],
      });
      navigate(attentionTargetRoute(attention, crewPreview));
    },
    [crewPreview, setPrefs],
  );

  const onAddProject = useCallback(
    () => setPalette("add-project"),
    [setPalette],
  );

  return {
    dockVariant,
    dockSummaries,
    focusedProjectId,
    crossAttention,
    onSelectAll,
    onSelectProject,
    onJumpAttention,
    onAddProject,
  };
}
