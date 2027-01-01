import type { Document, Point, Tool } from "./codeTypes";

export type Selection = { project: string; repo?: string; worktree?: string; revision?: string };
export type SavedTab = { path: string; point?: Point; text?: string; base?: string };
type SavedView = { active: string | null; second: string | null; tabs: SavedTab[]; terminal: boolean; tool: Tool | null; width: number };
type View = Omit<SavedView, "tabs"> & { docs: Document[] };
export type ReconnectDraftMap = Record<string, SavedTab[]>;

const STORAGE_PREFIX = "orbyn:code-recovery:v2:";
const RECONNECT_DRAFTS_KEY = "orbyn:code-reconnect-drafts:v1";
export const RECONNECT_DRAFT_TTL_MS = 5 * 60 * 1000;
const MAX_TABS = 20;
const MAX_DRAFT = 128 * 1024;
const MAX_TOTAL = 512 * 1024;

interface ReconnectEntry {
  savedAt: number;
  tabs: SavedTab[];
}

interface ReconnectEnvelope {
  savedAt?: number;
  drafts: Record<string, ReconnectEntry | SavedTab[]>;
}

// Key by stable constant prefix inside sessionStorage (already origin-scoped by the webview),
// completely independent of ephemeral `orbynd --port 0` service ports.
function key(part: string) {
  return STORAGE_PREFIX + part;
}

function read(part: string): unknown {
  try {
    const serialized = sessionStorage.getItem(key(part));
    return serialized !== null ? JSON.parse(serialized) : null;
  } catch {
    return null;
  }
}

export function remember(part: string, data: unknown): boolean {
  try {
    sessionStorage.setItem(key(part), JSON.stringify(data));
    return true;
  } catch { return false; }
}

export function forget(part: string): void {
  try {
    sessionStorage.removeItem(key(part));
    forgetReconnectDrafts(part);
  } catch {
    // Best-effort cleanup.
  }
}

export function previousSelection(): Selection | null {
  purgeExpiredReconnectDrafts();
  const value = read("root");
  if (!value || typeof value !== "object" || !("project" in value) || typeof value.project !== "string") return null;
  const worktree = "worktree" in value && typeof value.worktree === "string" ? value.worktree : undefined;
  const revision = "revision" in value && typeof value.revision === "string" ? value.revision : undefined;
  if ((worktree && !revision) || (!worktree && revision)) return null;
  return {
    project: value.project,
    ...(worktree ? { worktree } : {}),
    ...(revision ? { revision } : {}),
    repo: "repo" in value && typeof value.repo === "string" ? value.repo : undefined,
  };
}

export function previousMode() { return read("mode") === "ide" ? "ide" : "ade"; }

// Keep sensitive draft contents out of storage while never dropping dotfiles or
// normal source/style files (e.g. .gitignore, .github/workflows/ci.yml, tokens.css, token.ts).
const SECRET_DIRS = new Set([".ssh", ".gnupg", ".aws"]);
const SECRET_EXACT_NAMES = new Set([
  ".env",
  ".npmrc",
  ".netrc",
  ".pypirc",
  ".pgpass",
  ".htpasswd",
  ".dockercfg",
  "id_rsa",
  "id_dsa",
  "id_ecdsa",
  "id_ed25519",
  "credentials",
]);
const SECRET_EXTENSIONS = /\.(?:pem|key|pfx|p12|jks|kdbx|keystore)$/i;
const SECRET_DATA_FILE = /^(?:(?:.*[-_.])?(?:credentials?|secrets?|passwd|password)|service[-_]?account(?:[-_.].*)?)\.(?:json|ya?ml|toml|ini|cfg|conf|env|properties|txt)$/i;

export function isSecretFilePath(path: string): boolean {
  const parts = path.split("/").filter(Boolean);
  if (parts.length === 0) return false;
  for (let i = 0; i < parts.length - 1; i++) {
    if (SECRET_DIRS.has(parts[i]!.toLowerCase())) return true;
  }
  const name = parts[parts.length - 1]!.toLowerCase();
  if (SECRET_EXACT_NAMES.has(name)) return true;
  if (name.startsWith(".env.")) return true;
  if (/^id_(?:rsa|dsa|ecdsa|ed25519)(?:\..+)?$/.test(name)) return true;
  if (SECRET_EXTENSIONS.test(name)) return true;
  if (SECRET_DATA_FILE.test(name)) return true;
  return false;
}

export function safeDraft(path: string, text: string) {
  return text.length <= MAX_DRAFT && !isSecretFilePath(path) &&
    !/(?:-----BEGIN [^-]*PRIVATE KEY|(?:API[_-]?KEY|ACCESS[_-]?KEY(?:[_-]?ID)?|TOKEN|SECRET|PASSWORD|PASSWD|AUTHORIZATION|(?:\b|_)PASS)\b["']?\s*[:=]|\b(?:gh[opusr]_|xox[baprs]-|sk-[A-Za-z0-9_-]{16}|AKIA[A-Z0-9]{16})|:\/\/[^\s/]+:[^\s/]+@)/i.test(text);
}

// A missing disk revision marks a recovered draft with no readable baseline.
// An intentional empty edit still needs recovery and a discard confirmation.
export const unavailableDraft = (doc: Document) => !doc.file.revision && doc.recoveryBase !== undefined;
export const hasEdits = (doc: Document) =>
  doc.text !== doc.file.content || unavailableDraft(doc) || doc.conflictKind === "deleted_on_disk";

function validPath(path: unknown): path is string {
  return typeof path === "string" && path.length > 0 && path.length <= 4096 && !path.includes("\\");
}

function parsePoint(point: unknown): Point | undefined {
  if (!point || typeof point !== "object" || !("line" in point) || !("column" in point)) return undefined;
  const { line, column } = point;
  if (typeof line !== "number" || typeof column !== "number") return undefined;
  if (!Number.isSafeInteger(line) || !Number.isSafeInteger(column)) return undefined;
  return { line, column };
}

export function saveView(id: string, view: View, positions: Map<string, Point>, pending: readonly SavedTab[] = []) {
  let remaining = MAX_TOTAL;
  const tabs: SavedTab[] = [];
  const seen = new Set<string>();
  let complete = true;
  // Re-saving a live edit during background restoration must not erase the unread drafts.
  // Pending entries have already passed previousView's path, text and revision checks.
  const documents = [...view.docs].sort((a, b) => Number(hasEdits(b)) - Number(hasEdits(a))
    || Number(b.file.path === view.active) - Number(a.file.path === view.active));
  for (const tab of pending) {
    if (tab.text === undefined || !safeDraft(tab.path, tab.text)) continue;
    if (seen.has(tab.path)) continue;
    if (tabs.length >= MAX_TABS || tab.text.length > remaining) { complete = false; continue; }
    seen.add(tab.path);
    tabs.push(tab);
    remaining -= tab.text.length;
  }
  for (const doc of documents) {
    const { file, text, recoveryBase } = doc;
    const edited = hasEdits(doc);
    if (seen.has(file.path)) continue;
    if (tabs.length >= MAX_TABS || file.binary || file.truncated) {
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
    seen.add(file.path);
    tabs.push(tab);
  }
  for (const tab of pending) {
    if (tabs.length >= MAX_TABS) break;
    if (tab.text === undefined && !seen.has(tab.path)) {
      seen.add(tab.path);
      tabs.push(tab);
    }
  }
  // Prioritise the active and dirty tabs for admission only. Preserve the strip order on disk.
  const order = new Map([...view.docs.map(doc => doc.file.path), ...pending.map(tab => tab.path)].map((path, index) => [path, index]));
  tabs.sort((a, b) => (order.get(a.path) ?? 0) - (order.get(b.path) ?? 0));
  const open = (path: string | null) => tabs.some(tab => tab.path === path) ? path : null;
  const snapshot: SavedView = { tabs, active: open(view.active), second: open(view.second),
    tool: view.tool, terminal: view.terminal, width: view.width };
  return remember(id, snapshot) && complete;
}

export function previousView(id: string): SavedView | null {
  purgeExpiredReconnectDrafts();
  const value = read(id);
  if (!value || typeof value !== "object" || !("tabs" in value) || !Array.isArray(value.tabs)) return null;
  const tabs: SavedTab[] = [];
  for (const item of value.tabs.slice(0, MAX_TABS) as unknown[]) {
    if (!item || typeof item !== "object" || !("path" in item) || !validPath(item.path)) continue;
    const tab: SavedTab = { path: item.path };
    if ("text" in item && typeof item.text === "string" && safeDraft(item.path, item.text)
      && "base" in item && typeof item.base === "string") {
      tab.text = item.text;
      tab.base = item.base;
    }
    const point = "point" in item ? parsePoint(item.point) : undefined;
    if (point) tab.point = point;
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

type ReconnectEntryMap = Record<string, ReconnectEntry>;

function isValidReconnectTimestamp(savedAt: unknown, now: number): savedAt is number {
  return (
    typeof savedAt === "number" &&
    Number.isFinite(savedAt) &&
    now - savedAt <= RECONNECT_DRAFT_TTL_MS &&
    savedAt - now <= 60_000
  );
}

function writeReconnectEntries(entries: ReconnectEntryMap): boolean {
  if (Object.keys(entries).length === 0) {
    clearReconnectDrafts();
    return true;
  }
  try {
    sessionStorage.setItem(RECONNECT_DRAFTS_KEY, JSON.stringify({ drafts: entries }));
    return true;
  } catch {
    return false;
  }
}

/** Merge staged drafts into unexpired unopened roots and return an undo callback for touched keys. */
export function stageReconnectDrafts(drafts: ReconnectDraftMap, now?: number): (() => void) | null {
  const currentNow = () => now ?? Date.now();
  const stagedAt = currentNow();
  if (!Number.isFinite(stagedAt)) return null;
  const existing = readReconnectEntries(stagedAt);
  const prior = new Map<string, ReconnectEntry | undefined>();
  const expected = new Map<string, string | null>();
  const merged: ReconnectEntryMap = { ...existing };
  for (const [id, tabs] of Object.entries(drafts)) {
    prior.set(id, existing[id]);
    if (tabs.length === 0) {
      delete merged[id];
      expected.set(id, null);
    } else {
      merged[id] = { savedAt: stagedAt, tabs };
      expected.set(id, JSON.stringify(merged[id]));
    }
  }
  if (!writeReconnectEntries(merged)) return null;
  let undone = false;
  return () => {
    if (undone) return;
    undone = true;
    const undoNow = currentNow();
    const current = readReconnectEntries(undoNow);
    const restoredKeys: string[] = [];
    let changed = false;
    for (const [id, previous] of prior) {
      const actual = id in current ? JSON.stringify(current[id]) : null;
      if (actual !== expected.get(id)) continue;
      changed = true;
      if (previous && isValidReconnectTimestamp(previous.savedAt, undoNow)) {
        current[id] = previous;
        restoredKeys.push(id);
      } else {
        delete current[id];
      }
    }
    if (!changed || writeReconnectEntries(current)) return;
    for (const id of restoredKeys) delete current[id];
    if (!writeReconnectEntries(current)) clearReconnectDrafts();
  };
}

/** Remove staged reconnect drafts for specific roots and return an undo callback if rollback is needed. */
export function stageForgetReconnectDrafts(ids: Iterable<string>, now?: number): () => void {
  const currentNow = () => now ?? Date.now();
  const entries = readReconnectEntries(currentNow());
  const prior = new Map<string, ReconnectEntry | undefined>();
  let changed = false;
  for (const id of ids) {
    if (!prior.has(id)) prior.set(id, entries[id]);
    if (id in entries) {
      delete entries[id];
      changed = true;
    }
  }
  if (changed && !writeReconnectEntries(entries)) clearReconnectDrafts();
  let undone = false;
  return () => {
    if (undone) return;
    undone = true;
    const undoNow = currentNow();
    const current = readReconnectEntries(undoNow);
    let restored = false;
    for (const [id, previous] of prior) {
      if (id in current) continue;
      if (previous && isValidReconnectTimestamp(previous.savedAt, undoNow)) {
        current[id] = previous;
        restored = true;
      }
    }
    if (restored) writeReconnectEntries(current);
  };
}

/** One-shot in-tab handoff written only when the user explicitly requests "Reconnect & reapply drafts". */
export function saveReconnectDrafts(drafts: ReconnectDraftMap, now = Date.now()): boolean {
  return stageReconnectDrafts(drafts, now) !== null;
}

export function clearReconnectDrafts(): void {
  try {
    sessionStorage.removeItem(RECONNECT_DRAFTS_KEY);
  } catch {
    // Best-effort cleanup.
  }
}

function readReconnectEntries(now = Date.now()): ReconnectEntryMap {
  try {
    const raw = sessionStorage.getItem(RECONNECT_DRAFTS_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      clearReconnectDrafts();
      return {};
    }
    const candidate = parsed as Partial<ReconnectEnvelope>;
    const drafts = candidate.drafts;
    if (!drafts || typeof drafts !== "object" || Array.isArray(drafts)) {
      clearReconnectDrafts();
      return {};
    }
    const envelopeSavedAt = candidate.savedAt;
    const valid: ReconnectEntryMap = {};
    let pruned = false;
    for (const [id, rawEntry] of Object.entries(drafts)) {
      let savedAt: unknown;
      let tabs: unknown;
      if (Array.isArray(rawEntry)) {
        savedAt = envelopeSavedAt;
        tabs = rawEntry;
        pruned = true;
      } else if (rawEntry && typeof rawEntry === "object") {
        const entry = rawEntry as { savedAt?: unknown; tabs?: unknown };
        savedAt = "savedAt" in entry ? entry.savedAt : envelopeSavedAt;
        tabs = entry.tabs;
      } else {
        pruned = true;
        continue;
      }
      if (!Array.isArray(tabs) || !isValidReconnectTimestamp(savedAt, now)) {
        pruned = true;
        continue;
      }
      valid[id] = { savedAt, tabs: tabs as SavedTab[] };
    }
    if (Object.keys(valid).length === 0) {
      clearReconnectDrafts();
    } else if (pruned) {
      writeReconnectEntries(valid);
    }
    return valid;
  } catch {
    clearReconnectDrafts();
    return {};
  }
}

export function purgeExpiredReconnectDrafts(now = Date.now()): void {
  readReconnectEntries(now);
}

export function forgetReconnectDrafts(id: string, now = Date.now()): void {
  const entries = readReconnectEntries(now);
  if (!(id in entries)) return;
  delete entries[id];
  if (!writeReconnectEntries(entries)) clearReconnectDrafts();
}

export function takeReconnectDrafts(id: string, now = Date.now()): SavedTab[] {
  const entries = readReconnectEntries(now);
  const entry = entries[id];
  if (!entry || !Array.isArray(entry.tabs)) return [];
  delete entries[id];
  if (!writeReconnectEntries(entries)) clearReconnectDrafts();
  // Never truncate explicitly user-approved reconnect drafts; preserve every staged file.
  const tabs: SavedTab[] = [];
  for (const item of entry.tabs as unknown[]) {
    if (!item || typeof item !== "object" || !("path" in item) || !validPath(item.path)) continue;
    if (!("text" in item) || typeof item.text !== "string") continue;
    const tab: SavedTab = {
      path: item.path,
      text: item.text,
      base: "base" in item && typeof item.base === "string" ? item.base : "",
    };
    const point = "point" in item ? parsePoint(item.point) : undefined;
    if (point) tab.point = point;
    tabs.push(tab);
  }
  return tabs;
}
