import type { Thread } from "../../../api/types";
import type { Route } from "../../../product/state/route";

export type CodeNarrowTab = "explorer" | "editor" | "terminal" | "thread";
export type CodeSelectionPayload = { line: number; end: number; text: string };
export interface CodeSelectionResult {
  path: string;
  selection?: CodeSelectionPayload;
}

export interface CodeRepoOption {
  id: string;
  name: string;
  disabled?: boolean;
}

export interface CodeCheckoutOption {
  id: string;
  name: string;
  branch?: string | null;
  path: string;
  isMain: boolean;
  readOnlyReason?: string | null;
  disabled?: boolean;
}

export interface CodeActiveFileContext {
  path: string;
  line: number | null;
  endLine?: number | null;
  excerpt?: string | null;
  repoId?: string;
  repoName?: string;
}

export interface InheritedChatContext {
  projectId: string;
  worktreePath?: string;
  worktreeName?: string;
  threadId?: string;
}

export interface CodeChromeSnapshot {
  projectId: string | null;
  projectName: string | null;
  projectPath: string | null;
  branch: string | null;
  repoId?: string;
  repoName?: string | null;
  worktreeId?: string;
  worktreeName?: string | null;
  isMainWorktree: boolean;
  repos: readonly CodeRepoOption[];
  checkouts: readonly CodeCheckoutOption[];
  explorerOpen: boolean;
  terminalOpen: boolean;
  browserReadOnly: boolean;
  activeFile: CodeActiveFileContext | null;
  switchFolder(): void;
  selectRepo(repoId: string | undefined): void;
  selectCheckout(worktreeId: string): void;
  refreshCheckout(): void;
  toggleExplorer(): void;
  toggleTerminal(): void;
  openExplorer(): void;
  openEditor(): void;
  openTerminal(): void;
  openQuickOpen(): void;
  readSelection(): CodeSelectionResult | null;
}

const THREAD_DOCK_WIDTH_KEY = "orbyn.ide.threadDockWidth";
export const THREAD_DOCK_DEFAULT_WIDTH = 380;
export const THREAD_DOCK_MIN_WIDTH = 300;
export const THREAD_DOCK_MAX_WIDTH = 560;

export function viewportCssWidth(): number {
  if (typeof window === "undefined") return 1280;
  if (typeof document === "undefined") return window.innerWidth;
  const root = document.documentElement;
  const raw = root.style.getPropertyValue("zoom").trim() || getComputedStyle(root).getPropertyValue("zoom").trim();
  const parsed = !raw || raw === "normal" ? 1 : raw.endsWith("%") ? Number.parseFloat(raw) / 100 : Number.parseFloat(raw);
  const scale = Number.isFinite(parsed) && parsed > 0 ? parsed : 1;
  return window.innerWidth / scale;
}

export function maxThreadDockWidth(viewportWidth = viewportCssWidth()): number {
  if (!Number.isFinite(viewportWidth) || viewportWidth <= 0) return THREAD_DOCK_MAX_WIDTH;
  return Math.max(THREAD_DOCK_MIN_WIDTH, Math.min(THREAD_DOCK_MAX_WIDTH, Math.floor(viewportWidth * 0.5)));
}

export function clampThreadDockWidth(width: number, viewportWidth?: number): number {
  const max = viewportWidth === undefined ? THREAD_DOCK_MAX_WIDTH : maxThreadDockWidth(viewportWidth);
  if (!Number.isFinite(width)) return Math.min(max, THREAD_DOCK_DEFAULT_WIDTH);
  return Math.max(THREAD_DOCK_MIN_WIDTH, Math.min(max, Math.round(width)));
}

export function readStoredThreadDockWidth(viewportWidth?: number): number {
  try {
    const raw = window.localStorage.getItem(THREAD_DOCK_WIDTH_KEY);
    if (!raw) return clampThreadDockWidth(THREAD_DOCK_DEFAULT_WIDTH, viewportWidth);
    const parsed = Number(raw);
    return Number.isFinite(parsed)
      ? clampThreadDockWidth(parsed, viewportWidth)
      : clampThreadDockWidth(THREAD_DOCK_DEFAULT_WIDTH, viewportWidth);
  } catch {
    return clampThreadDockWidth(THREAD_DOCK_DEFAULT_WIDTH, viewportWidth);
  }
}

export function writeStoredThreadDockWidth(width: number, viewportWidth?: number): void {
  try {
    window.localStorage.setItem(THREAD_DOCK_WIDTH_KEY, String(clampThreadDockWidth(width, viewportWidth)));
  } catch {
    // Best-effort persistence.
  }
}

/** Resolves the active Chat route's project and checkout context when entering Code mode. */
export function resolveChatContextForCode(
  route: Route,
  threads: Record<string, Thread>,
): InheritedChatContext | null {
  if (route.name === "thread") {
    const thread = threads[route.id];
    if (!thread || thread.scratch || thread.project_removed || !thread.project_id) return null;
    const worktreePath = thread.worktree?.path || thread.cwd || undefined;
    const worktreeName = thread.worktree?.branch || undefined;
    return {
      projectId: thread.project_id,
      ...(worktreePath ? { worktreePath } : {}),
      ...(worktreeName ? { worktreeName } : {}),
      threadId: thread.id,
    };
  }
  if (route.name === "project") {
    return { projectId: route.projectId };
  }
  if (route.name === "new" && route.projectId) {
    return { projectId: route.projectId };
  }
  return null;
}

/**
 * Formats the single unified checkout pill without ever repeating the project name.
 * Returns a secondary badge only for multi-repo or non-main worktrees whose name differs from projectName.
 */
export function formatCheckoutPill(input: {
  projectName: string | null;
  branch: string | null;
  repoName?: string | null;
  worktreeName?: string | null;
  isMainWorktree: boolean;
  repoCount: number;
}): { project: string; branch: string | null; badge: string | null } {
  const project = input.projectName?.trim() || "Open folder";
  const branch = input.branch?.trim() || null;
  const projectLower = project.toLowerCase();
  const repoLabel = input.repoCount > 1 && input.repoName?.trim() ? input.repoName.trim() : null;
  const worktreeLabel = !input.isMainWorktree && input.worktreeName?.trim() ? input.worktreeName.trim() : null;
  let badge: string | null = null;
  if (repoLabel && repoLabel.toLowerCase() !== projectLower) {
    badge = repoLabel;
  } else if (
    worktreeLabel &&
    worktreeLabel.toLowerCase() !== projectLower &&
    worktreeLabel.toLowerCase() !== (branch ?? "").toLowerCase()
  ) {
    badge = worktreeLabel;
  }
  return { project, branch, badge };
}

/** Compact filename + line/range label for the docked Thread context chip. */
export function formatFileContextLabel(file: CodeActiveFileContext | null): string | null {
  if (!file?.path) return null;
  const name = file.path.split("/").pop() || file.path;
  if (file.line == null) return name;
  if (file.endLine != null && file.endLine !== file.line) {
    return `${name}:${file.line}–${file.endLine}`;
  }
  return `${name}:${file.line}`;
}
