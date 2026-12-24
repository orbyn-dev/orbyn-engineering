// Which Crew task made a pull request: the service's own run link read (`docs/crew-run-page.md`). The task's forge intent
// is the only thing that says so, so a branch name or a title never links. A client that can say is set once, at start; the
// service's own is the one installed, and a test swaps in its own.
import { ApiFailure } from "../../../api/client";
import { useConnection } from "../../../product/state/connection";
import { openCodeLocation, parseFileLocation } from "../../../product/state/navigation/codeNavigation";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { readRunLink } from "../flow/live/api";

export function resolveCrewProjectId(explicit?: string | null, threadId?: string | null): string | null {
  if (explicit) return explicit;
  if (threadId) {
    const threadProject = useWorkspace.getState().threads[threadId]?.project_id;
    if (threadProject) return threadProject;
  }
  if (typeof window !== "undefined") {
    const route = parseRoute(window.location.hash);
    if (route.name === "pulls" && route.project) return route.project;
    if (route.name === "crew" && route.repo) return route.repo;
    if (route.name === "project") return route.projectId;
    if (route.name === "thread") return useWorkspace.getState().threads[route.id]?.project_id ?? null;
  }
  const projects = useWorkspace.getState().projects.data;
  return projects && projects.length === 1 ? (projects[0]?.id ?? null) : null;
}

const ABSOLUTE_CREW_PATH = /^(?:[\\/]|[a-z]:)/i;

function sanitizeCrewPath(rawPath: string): { path: string; isDir: boolean } | null {
  const trimmed = rawPath.trim();
  // eslint-disable-next-line no-control-regex
  if (!trimmed || /[\u0000-\u001f\u007f]/.test(trimmed)) return null;
  if (ABSOLUTE_CREW_PATH.test(trimmed)) return null;
  const isDir = /\/\*\*?$|\/$/.test(trimmed);
  const clean = trimmed
    .replaceAll("\\", "/")
    .replace(/\/\*\*?$/, "")
    .replace(/\/+$/, "")
    .replace(/^(?:\.\/)+/, "");
  if (!clean || clean === "." || clean.includes("*")) return null;
  if (clean.split("/").some((segment) => segment === "..")) return null;
  return { path: clean, isDir };
}

/** Parse a Crew file/owned-path token (`src/a.ts`, `src/dir/`, `src/dir/**`) and open it in Code mode. */
export function openCrewPathInCode(
  rawPath: string,
  options: { projectId?: string | null; threadId?: string | null; worktreePath?: string | null; line?: number | null } = {},
): boolean {
  const sanitized = sanitizeCrewPath(rawPath);
  if (!sanitized) return false;
  const projectId = resolveCrewProjectId(options.projectId, options.threadId);
  if (!projectId) {
    useUi.getState().pushToast("Open a project first to view this file.");
    return false;
  }
  const parsed = sanitized.isDir
    ? { path: sanitized.path, line: null, endLine: null, column: null }
    : parseFileLocation(sanitized.path, options.line ?? null);
  if (!parsed.path || ABSOLUTE_CREW_PATH.test(parsed.path) || parsed.path.split(/[\\/]/).includes("..")) {
    return false;
  }
  void openCodeLocation({
    project_id: projectId,
    path: parsed.path,
    line: parsed.line,
    ...(parsed.endLine != null ? { endLine: parsed.endLine } : {}),
    column: parsed.column,
    switch_to_ide: true,
    ...(options.worktreePath ? { worktreePath: options.worktreePath } : {}),
    ...(sanitized.isDir ? { directory: true } : {}),
  }).catch(() => useUi.getState().pushToast("Couldn’t open this file in Code."));
  return true;
}

export function isClickableCrewPath(rawPath: string): boolean {
  return sanitizeCrewPath(rawPath) !== null;
}

export interface RunLink {
  /** The Crew task whose Flow read the Run tab shows. */
  task: string;
}

export interface RunLinkClient {
  forPull(project: string, number: number, signal?: AbortSignal): Promise<RunLink | null>;
}

/**
 * The service's answer for one pull request. It asks only while Crew Preview is on: with the flag off every Crew route
 * answers 404, which the browser logs as an error (`useCrewFlag`). With the flag on, a 404 means no Crew task made this
 * pull request, or a service older than the read, and both are the same answer here: no Run tab.
 */
const service: RunLinkClient = {
  forPull: async (project, number, signal) => {
    if (!useConnection.getState().crewPreview) return null;
    try {
      const link = await readRunLink(project, number, signal);
      return { task: link.task };
    } catch (error) {
      if (error instanceof ApiFailure && error.status === 404) return null;
      throw error;
    }
  },
};

let client: RunLinkClient = service;

export const runLinkClient = (): RunLinkClient => client;
/** Sets the client for a test; `null` puts the service's own answer back. */
export const setRunLinkClient = (next: RunLinkClient | null): void => {
  client = next ?? service;
};
