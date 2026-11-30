// Whether the block's project already has a crew, read once for the terminal drawer rather than once for each block. The
// crews read is the Flow inventory: its rows are lead threads, and the workspace's threads and thread list say which
// project each lead belongs to. A service that puts a project on the row itself is read too. While the read is loading
// or has failed the words are the safe ones ("Ask Crew to fix"), the same as a project that has a crew.
import { useEffect, useState } from "react";
import { useWorkspace } from "../../../product/state/workspace";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import { flowApi } from "../flow/live/api";
import { useCrewFlag } from "../flow/live/useCrewFlag";
import type { CrewBriefProject } from "./model";

type Read =
  | { status: "off" | "loading" }
  | { status: "error" }
  | { status: "ready"; crews: FlowCrewRow[] };

/** What a block needs to draw its quiet action; `null` hides it (Preview off, or no project known). */
export interface CrewBrief {
  project: CrewBriefProject;
  hasCrew: boolean;
}

const textOf = (row: FlowCrewRow, key: string): string | null => {
  const value = (row as unknown as Record<string, unknown>)[key];
  return typeof value === "string" && value !== "" ? value : null;
};

/** Whether one crews row names this project: by a project field, by a lead-thread id, or by the workspace's thread list. */
export function crewBelongsToProject(
  row: FlowCrewRow,
  project: CrewBriefProject,
  threads: Record<string, { project_id: string }>,
  threadIds: readonly string[] | undefined,
): boolean {
  for (const key of ["project", "project_id", "projectId", "project_name", "projectName"]) {
    const named = textOf(row, key);
    if (named !== null && (named === project.id || named === project.name)) return true;
    const value = (row as unknown as Record<string, unknown>)[key];
    if (typeof value === "object" && value !== null) {
      const nested = value as Record<string, unknown>;
      if (nested.id === project.id || nested.name === project.name) return true;
    }
  }
  if (row.id === project.id || row.id === project.name) return true;
  if (threads[row.id]?.project_id === project.id) return true;
  return threadIds?.includes(row.id) === true;
}

/**
 * The drawer's crew brief action. It asks for the crews once when Crew Preview is on, however many blocks the drawer
 * holds, and answers `Ask Crew to fix` until that read settles.
 */
export function useCrewBrief(threadId: string): CrewBrief | null {
  const on = useCrewFlag();
  const thread = useWorkspace((state) => state.threads[threadId]);
  const projects = useWorkspace((state) => state.projects.data);
  const threads = useWorkspace((state) => state.threads);
  const projectId = thread?.project_id ?? null;
  const threadIds = useWorkspace((state) => (projectId === null ? undefined : state.threadIds[projectId]?.data));
  const [read, setRead] = useState<Read>({ status: "off" });

  useEffect(() => {
    if (!on || projectId === null) {
      setRead({ status: "off" });
      return;
    }
    let live = true;
    const controller = new AbortController();
    setRead({ status: "loading" });
    flowApi.crews(controller.signal).then(
      (crews) => {
        if (live) setRead({ status: "ready", crews });
      },
      () => {
        if (live) setRead({ status: "error" });
      },
    );
    return () => {
      live = false;
      controller.abort();
    };
  }, [on, projectId]);

  if (!on || projectId === null) return null;
  const project: CrewBriefProject = {
    id: projectId,
    name: projects?.find((one) => one.id === projectId)?.name ?? projectId,
  };
  const hasCrew = read.status !== "ready" || read.crews.some((row) => crewBelongsToProject(row, project, threads, threadIds));
  return { project, hasCrew };
}
