import type { IdeOpenFileRequest } from "../../../api/types";

export type OpenCodeLocation = IdeOpenFileRequest & {
  worktreeId?: string;
  repoId?: string;
  worktreePath?: string;
  endLine?: number | null;
  directory?: boolean;
};

export interface ParsedFileLocation {
  path: string;
  line: number | null;
  endLine: number | null;
  column: number | null;
}

const positiveInt = (value: string | undefined): number | null => {
  if (!value) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed >= 1 ? parsed : null;
};

/** Parse `#L10`, `#L10C4`, `#L10-L20`, `:10`, `:10:4`, or `:10-20` suffixes cleanly. */
export function parseFileLocation(raw: string, fallbackLine: number | null = null): ParsedFileLocation {
  const trimmed = raw.trim();
  const hashRange = /^(.*?)#L(\d+)(?:C(\d+))?(?:-L?(\d+)(?:C\d+)?)?$/i.exec(trimmed);
  if (hashRange && hashRange[1]) {
    const start = positiveInt(hashRange[2]);
    const column = positiveInt(hashRange[3]);
    const endRaw = positiveInt(hashRange[4]);
    const endLine = start !== null && endRaw !== null && endRaw >= start ? endRaw : null;
    if (start !== null) return { path: hashRange[1], line: start, endLine, column };
  }
  const colonRange = /^(.*?):(\d+)-(\d+)$/.exec(trimmed);
  if (colonRange && colonRange[1]) {
    const start = positiveInt(colonRange[2]);
    const end = positiveInt(colonRange[3]);
    if (start !== null && end !== null && end >= start) {
      return { path: colonRange[1], line: start, endLine: end, column: null };
    }
  }
  const colonLineCol = /^(.*?):(\d+)(?::(\d+))?$/.exec(trimmed);
  if (colonLineCol && colonLineCol[1]) {
    const line = positiveInt(colonLineCol[2]);
    const column = positiveInt(colonLineCol[3]);
    if (line !== null) return { path: colonLineCol[1], line, endLine: null, column };
  }
  return { path: trimmed, line: fallbackLine, endLine: null, column: null };
}

/** Keep camelCase (local IdeWorkspace) and snake_case (POST /api/ide/open) checkout fields in sync. */
export function normalizeCodeLocation(target: OpenCodeLocation): OpenCodeLocation {
  const { endLine: rawEndLine, ...rest } = target;
  const worktreeId = target.worktreeId ?? target.worktree_id;
  const repoId = target.repoId ?? target.repo_id;
  const worktreePath = target.worktreePath ?? target.worktree_path;
  const line = target.line ?? null;
  const endLine = rawEndLine != null && line != null && rawEndLine >= line ? rawEndLine : undefined;
  return {
    ...rest,
    line,
    column: target.column ?? null,
    ...(endLine !== undefined ? { endLine } : {}),
    ...(worktreeId ? { worktreeId, worktree_id: worktreeId } : {}),
    ...(repoId ? { repoId, repo_id: repoId } : {}),
    ...(worktreePath ? { worktreePath, worktree_path: worktreePath } : {}),
  };
}

/** Wire payload for `POST /api/ide/open` preserving optional checkout coordinates (#4756). */
export function toIdeOpenFileRequest(target: OpenCodeLocation): IdeOpenFileRequest {
  const normalized = normalizeCodeLocation(target);
  return {
    project_id: normalized.project_id,
    path: normalized.path,
    line: normalized.line,
    column: normalized.column,
    switch_to_ide: normalized.switch_to_ide,
    ...(normalized.worktree_id ? { worktree_id: normalized.worktree_id } : {}),
    ...(normalized.repo_id ? { repo_id: normalized.repo_id } : {}),
    ...(normalized.worktree_path ? { worktree_path: normalized.worktree_path } : {}),
  };
}

type OpenLocation = (target: OpenCodeLocation) => Promise<void>;
let openLocation: OpenLocation | undefined;

/** Registered by the workspace host. Reviews can request a file without loading the editor. */
export function registerCodeNavigation(open: OpenLocation) {
  openLocation = open;
}

export async function openCodeLocation(target: OpenCodeLocation) {
  if (!openLocation) throw new Error("The Code workspace is unavailable.");
  await openLocation(normalizeCodeLocation(target));
}
