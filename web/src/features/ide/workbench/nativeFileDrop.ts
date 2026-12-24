import { canSendPersonKey } from "../../../api/personKey";
import type { Project } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { openCodeLocation } from "../../../product/state/navigation/codeNavigation";
import { useUi } from "../../../product/state/ui";
import { useExplorer } from "../../workspace";
import { checkoutApi, codeRoots } from "../api";
import { folderPrefixesFor } from "../session/codeBufferBridge";
import type { CodeSession } from "../session/codeSession";

export interface ActiveDropCheckout {
  projectId: string;
  repoId?: string;
  row: ExplorerWorktree;
  rows: readonly ExplorerWorktree[];
  session: CodeSession;
}

export interface DroppedRootCandidate {
  projectId: string;
  repoId?: string;
  worktreeId?: string;
  revision?: string;
  rootPath: string;
}

export type DropResolution =
  | { kind: "active"; relativePath: string; trailingSlash: boolean }
  | { kind: "known"; candidate: DroppedRootCandidate; relativePath: string; trailingSlash: boolean }
  | { kind: "external"; rawPath: string };

function normalizeFsPath(raw: string): string {
  let slashed = raw.trim().replaceAll("\\", "/");
  if (slashed.startsWith("//?/UNC/") || slashed.startsWith("//?/unc/")) {
    slashed = "//" + slashed.slice(8);
  } else if (/^\/\/\?\/[A-Za-z]:(?:\/|$)/.test(slashed)) {
    slashed = slashed.slice(4);
  }
  if (slashed === "/" || /^[A-Za-z]:\/$/.test(slashed)) return slashed;
  return slashed.replace(/\/+$/, "");
}

function isWindowsPath(normalized: string): boolean {
  return /^[A-Za-z]:(?:\/|$)/.test(normalized) || normalized.startsWith("//");
}

function pathMatchKey(raw: string): string {
  const norm = normalizeFsPath(raw);
  return isWindowsPath(norm) ? norm.toLowerCase() : norm;
}

function hasTrailingSlash(raw: string): boolean {
  const trimmed = raw.trim();
  return trimmed.length > 1 && /[\\/]+$/.test(trimmed);
}

/**
 * Computes the normalized checkout-relative path when `droppedPath` resides inside `rootPath`,
 * `""` when it equals `rootPath`, or `null` when it lies outside or traverses upward.
 */
export function relativePathWithinRoot(rootPath: string, droppedPath: string): string | null {
  if (!rootPath || !droppedPath || rootPath.includes("\0") || droppedPath.includes("\0")) return null;
  const root = normalizeFsPath(rootPath);
  const candidate = normalizeFsPath(droppedPath);
  if (!root || !candidate) return null;
  const caseInsensitive = isWindowsPath(root) || isWindowsPath(candidate);
  const rootKey = caseInsensitive ? root.toLowerCase() : root;
  const candidateKey = caseInsensitive ? candidate.toLowerCase() : candidate;
  if (candidateKey === rootKey) return "";
  const prefix = rootKey.endsWith("/") ? rootKey : `${rootKey}/`;
  if (!candidateKey.startsWith(prefix)) return null;
  const rel = candidate.slice(prefix.length);
  const segments = rel.split("/");
  if (segments.some((segment) => !segment || segment === "." || segment === "..")) return null;
  return rel;
}

function collectKnownCandidates(
  active: ActiveDropCheckout | null,
  projects: readonly Project[],
): DroppedRootCandidate[] {
  const validProjects = new Set(projects.map((project) => project.id));
  const candidates: DroppedRootCandidate[] = [];
  const seen = new Set<string>();
  const add = (candidate: DroppedRootCandidate) => {
    const key = `${candidate.projectId}:${candidate.repoId ?? ""}:${candidate.worktreeId ?? ""}:${pathMatchKey(candidate.rootPath)}`;
    if (!candidate.rootPath || seen.has(key)) return;
    seen.add(key);
    candidates.push(candidate);
  };

  if (active) {
    for (const row of active.rows) {
      if (row.id !== active.row.id && row.path) {
        add({
          projectId: active.projectId,
          repoId: active.repoId,
          worktreeId: row.id,
          revision: row.checkout_revision,
          rootPath: row.path,
        });
      }
    }
  }

  const explorerWorktrees = useExplorer.getState().worktrees;
  for (const [projectId, kept] of Object.entries(explorerWorktrees)) {
    if (validProjects.size > 0 && !validProjects.has(projectId)) continue;
    for (const row of kept?.data?.worktrees ?? []) {
      if (active && !active.repoId && projectId === active.projectId && row.id === active.row.id) continue;
      if (row.path) {
        add({
          projectId,
          worktreeId: row.id,
          revision: row.checkout_revision,
          rootPath: row.path,
        });
      }
    }
  }

  for (const project of projects) {
    if (project.path) add({ projectId: project.id, rootPath: project.path });
  }

  candidates.sort((a, b) => normalizeFsPath(b.rootPath).length - normalizeFsPath(a.rootPath).length);
  return candidates;
}

export function resolveDroppedPath(
  rawPath: string,
  active: ActiveDropCheckout | null,
  projects: readonly Project[],
): DropResolution {
  const trailingSlash = hasTrailingSlash(rawPath);
  if (active?.row.path) {
    const activeRel = relativePathWithinRoot(active.row.path, rawPath);
    if (activeRel !== null) {
      return { kind: "active", relativePath: activeRel, trailingSlash };
    }
  }
  for (const candidate of collectKnownCandidates(active, projects)) {
    const rel = relativePathWithinRoot(candidate.rootPath, rawPath);
    if (rel !== null) {
      return { kind: "known", candidate, relativePath: rel, trailingSlash };
    }
  }
  return { kind: "external", rawPath };
}

function expandFolderInSession(session: CodeSession, relativePath: string): void {
  const prefixes = folderPrefixesFor(relativePath);
  session.store.setState((state) => ({
    tool: "Explorer",
    diff: null,
    loading: "",
    error: "",
    expanded: [...new Set([...state.expanded, ...prefixes])],
  }));
}

async function openDroppedInSession(
  session: CodeSession,
  relativePath: string,
  trailingSlash: boolean,
): Promise<void> {
  if (!relativePath || trailingSlash) {
    expandFolderInSession(session, relativePath);
    return;
  }
  await session.open(relativePath, true);
  if (session.find(relativePath) || !session.store.getState().error) return;
  if (typeof session.api.tree === "function") {
    try {
      await session.api.tree(relativePath);
      expandFolderInSession(session, relativePath);
    } catch {
      // Not a directory; leave the file read error visible.
    }
  }
}

async function probeKnownDirectory(candidate: DroppedRootCandidate, relativePath: string): Promise<boolean> {
  try {
    let worktreeId = candidate.worktreeId;
    let revision = candidate.revision;
    if (!worktreeId || !revision) {
      const fetched = await codeRoots(candidate.projectId, candidate.repoId);
      const targetKey = pathMatchKey(candidate.rootPath);
      const match = fetched.worktrees.find((row) =>
        worktreeId ? row.id === worktreeId : pathMatchKey(row.path) === targetKey,
      );
      worktreeId = match?.id;
      revision = match?.checkout_revision;
    }
    if (!worktreeId || !revision) return false;
    const api = checkoutApi({
      projectId: candidate.projectId,
      repoId: candidate.repoId,
      worktreeId,
      revision,
    });
    if (typeof api.tree !== "function") return false;
    await api.tree(relativePath);
    return true;
  } catch {
    return false;
  }
}

export async function handleNativeFileDrop(
  rawPaths: unknown,
  active: ActiveDropCheckout | null,
  projects: readonly Project[],
): Promise<void> {
  if (!canSendPersonKey()) return;
  if (typeof document !== "undefined" && document.querySelector('.main-view[hidden] .code-workspace')) return;
  if (!Array.isArray(rawPaths)) return;
  const paths = rawPaths.filter((item): item is string => typeof item === "string" && item.trim().length > 0);
  if (paths.length === 0) return;

  let externalCount = 0;
  for (const rawPath of paths) {
    const resolved = resolveDroppedPath(rawPath, active, projects);
    if (resolved.kind === "active" && active) {
      await openDroppedInSession(active.session, resolved.relativePath, resolved.trailingSlash);
    } else if (resolved.kind === "known") {
      const isDir =
        resolved.relativePath === ""
        || resolved.trailingSlash
        || await probeKnownDirectory(resolved.candidate, resolved.relativePath);
      await openCodeLocation({
        project_id: resolved.candidate.projectId,
        ...(resolved.candidate.repoId ? { repoId: resolved.candidate.repoId } : {}),
        ...(resolved.candidate.worktreeId ? { worktreeId: resolved.candidate.worktreeId } : {}),
        worktreePath: resolved.candidate.rootPath,
        path: isDir ? (resolved.relativePath || ".") : resolved.relativePath,
        ...(isDir ? { directory: true } : {}),
        line: null,
        column: null,
        switch_to_ide: true,
      }).catch(() => undefined);
    } else {
      externalCount += 1;
    }
  }

  if (externalCount > 0) {
    useUi.getState().pushToast(
      externalCount === 1
        ? "That file is outside your open projects. Use Open Folder to add its folder."
        : "Some dropped files are outside your open projects. Use Open Folder to add their folder.",
    );
  }
}
