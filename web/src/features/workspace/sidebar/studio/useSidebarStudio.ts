import { useCallback, useMemo } from "react";
import type { Project, Thread } from "../../../../api/types";
import { useLayoutWidth } from "../../../../lib/useLayout";
import type { Route } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import type { DelegatedBotSummary } from "../threadBots";
import {
  summarizeCrossProjectAttention,
  summarizeProjectsForDock,
} from "./projectDockModel";

export function useSidebarStudio(params: {
  route: Route;
  projects: readonly Project[];
  allThreads: readonly Thread[];
  threadsById: Record<string, Thread>;
  projectFilter: readonly string[];
  waitingTerminals: ReadonlySet<string>;
  botsByThread: ReadonlyMap<string, readonly DelegatedBotSummary[]>;
}) {
  const {
    route,
    projects,
    allThreads,
    threadsById,
    projectFilter,
    waitingTerminals,
    botsByThread,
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
      ),
    [projectFilter, dockSummaries],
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
    (targetProjectId: string | null) =>
      setPrefs({ projectFilter: targetProjectId ? [targetProjectId] : [] }),
    [setPrefs],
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
