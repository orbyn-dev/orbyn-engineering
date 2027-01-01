import { api } from "../../../api/client";
import { canSendPersonKey } from "../../../api/personKey";
import { primaryEditor } from "../../../product/composer/editorPreferences";
import { useUi } from "../../../product/state/ui";
import { dirty, errorText, nameOf, type CodeSession, type Document } from "../session/codeSession";
import type { FileHandoff } from "../tools/useFileHandoff";

export const SIDEBAR_MIN_WIDTH = 180;
export const SIDEBAR_MAX_WIDTH = 420;
export const SIDEBAR_DEFAULT_WIDTH = 252;
const SIDEBAR_STORAGE_KEY = "orbyn.ide.sidebarWidth";

export const SPLIT_MIN_RATIO = 0.25;
export const SPLIT_MAX_RATIO = 0.75;
export const SPLIT_DEFAULT_RATIO = 0.5;
const SPLIT_STORAGE_KEY = "orbyn.ide.splitRatio";

export function clampSidebarWidth(value: number): number {
  if (!Number.isFinite(value)) return SIDEBAR_DEFAULT_WIDTH;
  return Math.round(Math.max(SIDEBAR_MIN_WIDTH, Math.min(SIDEBAR_MAX_WIDTH, value)));
}

export function readStoredSidebarWidth(): number {
  try {
    const raw = window.localStorage.getItem(SIDEBAR_STORAGE_KEY);
    if (!raw) return SIDEBAR_DEFAULT_WIDTH;
    const parsed = Number(raw);
    return Number.isFinite(parsed) ? clampSidebarWidth(parsed) : SIDEBAR_DEFAULT_WIDTH;
  } catch {
    return SIDEBAR_DEFAULT_WIDTH;
  }
}

export function writeStoredSidebarWidth(width: number): void {
  try {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, String(clampSidebarWidth(width)));
  } catch {
    // Storage may be unavailable in private browsing or locked sandboxes.
  }
}

export function clampSplitRatio(value: number): number {
  if (!Number.isFinite(value)) return SPLIT_DEFAULT_RATIO;
  return Math.max(SPLIT_MIN_RATIO, Math.min(SPLIT_MAX_RATIO, value));
}

export function readStoredSplitRatio(): number {
  try {
    const raw = window.localStorage.getItem(SPLIT_STORAGE_KEY);
    if (!raw) return SPLIT_DEFAULT_RATIO;
    const parsed = Number(raw);
    return Number.isFinite(parsed) ? clampSplitRatio(parsed) : SPLIT_DEFAULT_RATIO;
  } catch {
    return SPLIT_DEFAULT_RATIO;
  }
}

export function writeStoredSplitRatio(ratio: number): void {
  try {
    window.localStorage.setItem(SPLIT_STORAGE_KEY, clampSplitRatio(ratio).toFixed(4));
  } catch {
    // Storage may be unavailable.
  }
}

export interface TabLabel {
  name: string;
  dir: string;
}

/**
 * Computes tab display names, adding the shortest disambiguating parent directory
 * whenever two or more open tabs share the same basename.
 */
export function disambiguateTabLabels(paths: readonly string[]): Map<string, TabLabel> {
  const byName = new Map<string, string[]>();
  for (const path of paths) {
    const name = nameOf(path);
    const group = byName.get(name);
    if (group) group.push(path);
    else byName.set(name, [path]);
  }
  const result = new Map<string, TabLabel>();
  for (const [name, group] of byName) {
    if (group.length === 1) {
      result.set(group[0]!, { name, dir: "" });
      continue;
    }
    const splitDirs = group.map((p) => {
      const parts = p.split("/");
      parts.pop();
      return parts;
    });
    for (let i = 0; i < group.length; i += 1) {
      const dirs = splitDirs[i]!;
      let depth = 1;
      let label = "";
      while (depth <= dirs.length) {
        const candidate = dirs.slice(dirs.length - depth).join("/");
        const collides = splitDirs.some(
          (other, j) => j !== i && other.slice(Math.max(0, other.length - depth)).join("/") === candidate,
        );
        label = candidate;
        if (!collides) break;
        depth += 1;
      }
      result.set(group[i]!, { name, dir: label });
    }
  }
  return result;
}

/** Purely reorders open tab documents on drag-and-drop. */
export function reorderDocs(
  docs: readonly Document[],
  fromPath: string,
  toPath: string,
  side: "before" | "after",
): Document[] {
  if (fromPath === toPath) return [...docs];
  const fromIdx = docs.findIndex((doc) => doc.file.path === fromPath);
  const toIdx = docs.findIndex((doc) => doc.file.path === toPath);
  if (fromIdx < 0 || toIdx < 0) return [...docs];
  const next = [...docs];
  const [moved] = next.splice(fromIdx, 1);
  if (!moved) return [...docs];
  const targetIdx = next.findIndex((doc) => doc.file.path === toPath);
  const insertAt = side === "before" ? targetIdx : targetIdx + 1;
  next.splice(insertAt, 0, moved);
  return next;
}

function closeCleanTabs(session: CodeSession, paths: readonly string[]): boolean {
  let closed = false;
  for (const path of paths) {
    const live = session.find(path);
    if (live && !dirty(live) && !live.saving) {
      session.close(path);
      closed = true;
    }
  }
  return closed;
}

export function closeOtherTabs(session: CodeSession, keepPath: string): boolean {
  const paths = session.store.getState().docs
    .filter((doc) => doc.file.path !== keepPath)
    .map((doc) => doc.file.path);
  return closeCleanTabs(session, paths);
}

export function closeTabsToRight(session: CodeSession, fromPath: string): boolean {
  const { docs } = session.store.getState();
  const idx = docs.findIndex((doc) => doc.file.path === fromPath);
  if (idx < 0) return false;
  return closeCleanTabs(session, docs.slice(idx + 1).map((doc) => doc.file.path));
}

export function closeSavedTabs(session: CodeSession): boolean {
  const paths = session.store.getState().docs.map((doc) => doc.file.path);
  return closeCleanTabs(session, paths);
}

export function findTabCloseFocusTarget(area: HTMLElement | null): HTMLElement | null {
  if (!area?.isConnected || area.closest("[inert], [hidden]")) return null;
  const usable = (el: HTMLElement | null) =>
    el && !el.closest("[inert], [hidden]") && !el.matches(":disabled") ? el : null;
  const tabs = area.matches(".code-tabs") ? area : area.querySelector<HTMLElement>(".code-tabs");
  return (
    usable(tabs?.querySelector<HTMLElement>('[role="tab"][tabindex="0"]') ?? null) ??
    usable(area.querySelector<HTMLElement>(".code-center button:not(:disabled)")) ??
    usable(tabs?.querySelector<HTMLElement>('[aria-label="Quick open"]:not(:disabled)') ?? null) ??
    usable(document.querySelector<HTMLElement>(".code-quick-open:not(:disabled)"))
  );
}

export function scheduleTabCloseFocus(area: HTMLElement | null): () => void {
  const id = requestAnimationFrame(() => {
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement) return;
    findTabCloseFocusTarget(area)?.focus();
  });
  return () => cancelAnimationFrame(id);
}

export async function revealInFinder(session: CodeSession, path: string): Promise<void> {
  if (!canSendPersonKey() || typeof session.api.openOutside !== "function") return;
  try {
    await session.api.openOutside({ path, reveal: true });
  } catch (failure) {
    session.store.setState({ error: errorText(failure) });
  }
}

export async function openInOutsideEditor(
  session: CodeSession,
  path: string,
  files?: FileHandoff,
  pos?: { line: number; column?: number },
): Promise<void> {
  if (!canSendPersonKey()) return;
  if (typeof session.api.openOutside !== "function") {
    files?.outside(path);
    return;
  }
  try {
    const editors = await api.editors();
    const editor = primaryEditor(editors, useUi.getState().preferredEditor);
    if (!editor) throw new Error("No outside editor is installed.");
    await session.api.openOutside({
      path,
      editor: editor.id,
      ...(pos?.line ? { line: pos.line, ...(pos.column ? { column: pos.column } : {}) } : {}),
    });
  } catch (failure) {
    session.store.setState({ error: errorText(failure) });
  }
}
