import { serviceUrl } from "../../../api/origin";
import type { Document, Point, Tool } from "./codeTypes";

export type Selection = { project: string; repo?: string; worktree?: string; revision?: string };
export type SavedTab = { path: string; point?: Point; text?: string; base?: string };
type SavedView = { active: string | null; second: string | null; tabs: SavedTab[]; terminal: boolean; tool: Tool | null; width: number };
type View = Omit<SavedView, "tabs"> & { docs: Document[] };
const MAX_TABS = 20;
const MAX_DRAFT = 128 * 1024;
const MAX_TOTAL = 512 * 1024;

function key(part: string) {
  return "orbyn.code.v1:" + JSON.stringify([new URL(serviceUrl("/"), window.location.href).origin, part]);
}

function read(part: string): unknown {
  try {
    const serialized = sessionStorage.getItem(key(part));
    return serialized ? JSON.parse(serialized) : null;
  } catch { return null; }
}

export function remember(part: string, data: unknown): boolean {
  try {
    sessionStorage.setItem(key(part), JSON.stringify(data));
    return true;
  } catch { return false; }
}

export function previousSelection(): Selection | null {
  const value = read("root");
  if (!value || typeof value !== "object" || !("project" in value) || typeof value.project !== "string") return null;
  if (!("worktree" in value) || typeof value.worktree !== "string" || !("revision" in value) || typeof value.revision !== "string") return null;
  return { project: value.project, worktree: value.worktree, revision: value.revision,
    repo: "repo" in value && typeof value.repo === "string" ? value.repo : undefined };
}

export function previousMode() { return read("mode") === "ide" ? "ide" : "ade"; }

// Keep recovery out of synced preferences, localStorage and the conversation store.
// Files likely to contain credentials stay exclusively in this window's memory.
function protectedPath(path: string) {
  return /(?:^|\/)(?:\.[^/]+|id_[^/]+|[^/]*(?:credentials?|secrets?|password|tokens?)[^/]*|[^/]+\.(?:pem|key|pfx|p12|jks|kdbx))(?:\/|$)/i.test(path);
}

export function safeDraft(path: string, text: string) {
  return text.length <= MAX_DRAFT && !protectedPath(path) &&
    !/(?:-----BEGIN [^-]*PRIVATE KEY|(?:API[_-]?KEY|ACCESS[_-]?KEY(?:[_-]?ID)?|TOKEN|SECRET|PASSWORD|PASSWD|AUTHORIZATION|(?:\b|_)PASS)\b["']?\s*[:=]|\b(?:gh[opusr]_|xox[baprs]-|sk-[A-Za-z0-9_-]{16}|AKIA[A-Z0-9]{16})|:\/\/[^\s/]+:[^\s/]+@)/i.test(text);
}

// A missing disk revision marks a recovered draft with no readable baseline.
// An intentional empty edit still needs recovery and a discard confirmation.
export const unavailableDraft = (doc: Document) => !doc.file.revision && doc.recoveryBase !== undefined;
export const hasEdits = (doc: Document) => doc.text !== doc.file.content || unavailableDraft(doc);

export function saveView(id: string, view: View, positions: Map<string, Point>, pending: readonly SavedTab[] = []) {
  let remaining = MAX_TOTAL;
  const tabs: SavedTab[] = [];
  let complete = true;
  // Re-saving a live edit during background restoration must not erase the unread drafts.
  // Pending entries have already passed previousView's path, text and revision checks.
  const documents = [...view.docs].sort((a, b) => Number(hasEdits(b)) - Number(hasEdits(a))
    || Number(b.file.path === view.active) - Number(a.file.path === view.active));
  for (const tab of pending) {
    if (tab.text === undefined || protectedPath(tab.path) || !safeDraft(tab.path, tab.text)) continue;
    if (tabs.length >= MAX_TABS || tab.text.length > remaining) { complete = false; continue; }
    tabs.push(tab);
    remaining -= tab.text.length;
  }
  for (const doc of documents) {
    const { file, text, recoveryBase } = doc;
    const edited = hasEdits(doc);
    if (tabs.length >= MAX_TABS || protectedPath(file.path) || file.binary || file.truncated) {
      if (edited) complete = false;
      continue;
    }
    const tab: SavedTab = { path: file.path, point: positions.get(file.path) };
    if (edited) {
      if (text.length <= remaining && safeDraft(file.path, text) && safeDraft(file.path, file.content)) {
        tab.text = text;
        tab.base = recoveryBase ?? file.revision;
        remaining -= text.length;
      } else complete = false;
    }
    tabs.push(tab);
  }
  for (const tab of pending) {
    if (tabs.length >= MAX_TABS) break;
    if (tab.text === undefined && !protectedPath(tab.path)) tabs.push(tab);
  }
  // Prioritise the active and dirty tabs for admission only. Preserve the strip order on disk.
  const order = new Map([...view.docs.map(doc => doc.file.path), ...pending.map(tab => tab.path)].map((path, index) => [path, index]));
  tabs.sort((a, b) => order.get(a.path)! - order.get(b.path)!);
  const open = (path: string | null) => tabs.some(tab => tab.path === path) ? path : null;
  const snapshot: SavedView = { tabs, active: open(view.active), second: open(view.second),
    tool: view.tool, terminal: view.terminal, width: view.width };
  return remember(id, snapshot) && complete;
}

export function previousView(id: string): SavedView | null {
  const value = read(id);
  if (!value || typeof value !== "object" || !("tabs" in value) || !Array.isArray(value.tabs)) return null;
  const tabs: SavedTab[] = [];
  for (const item of value.tabs.slice(0, MAX_TABS) as unknown[]) {
    if (!item || typeof item !== "object" || !("path" in item) || typeof item.path !== "string"
      || protectedPath(item.path) || item.path.length > 4096 || !item.path || item.path.includes("\\")) continue;
    const tab: SavedTab = { path: item.path };
    if ("text" in item && typeof item.text === "string" && safeDraft(item.path, item.text)
      && "base" in item && typeof item.base === "string") {
      tab.text = item.text;
      tab.base = item.base;
    }
    if ("point" in item && item.point && typeof item.point === "object" && "line" in item.point && "column" in item.point
      && typeof item.point.line === "number" && typeof item.point.column === "number"
      && Number.isSafeInteger(item.point.line) && Number.isSafeInteger(item.point.column)) {
      tab.point = { line: item.point.line, column: item.point.column };
    }
    tabs.push(tab);
  }
  const tool = "tool" in value ? value.tool : undefined;
  return {
    tabs,
    active: "active" in value && typeof value.active === "string" ? value.active : null,
    second: "second" in value && typeof value.second === "string" ? value.second : null,
    width: "width" in value && typeof value.width === "number" ? Math.max(220, Math.min(320, value.width)) : 252,
    terminal: "terminal" in value && value.terminal === true,
    tool: tool === "Source Control" || tool === "Search" || tool === null ? tool : "Explorer",
  };
}
