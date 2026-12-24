import type { Document, Point, Tool } from "./codeTypes";

export type Selection = { project: string; repo?: string; worktree?: string; revision?: string };
export type SavedTab = { path: string; point?: Point; text?: string; base?: string };
type SavedView = { active: string | null; second: string | null; tabs: SavedTab[]; terminal: boolean; tool: Tool | null; width: number };
type View = Omit<SavedView, "tabs"> & { docs: Document[] };
export type ReconnectDraftMap = Record<string, SavedTab[]>;

const STORAGE_PREFIX = "orbyn:code-recovery:v2:";
const LEGACY_PREFIX = "orbyn.code.v1:";
const RECONNECT_DRAFTS_KEY = "orbyn:code-reconnect-drafts:v1";
export const RECONNECT_DRAFT_TTL_MS = 5 * 60 * 1000;
const MAX_TABS = 20;
const MAX_DRAFT = 128 * 1024;
const MAX_TOTAL = 512 * 1024;

interface ReconnectEnvelope {
  savedAt: number;
  drafts: ReconnectDraftMap;
}

// Key by stable constant prefix inside sessionStorage (already origin-scoped by the webview),
// completely independent of ephemeral `orbynd --port 0` service ports.
function key(part: string) {
  return STORAGE_PREFIX + part;
}

function legacyKeysFor(part: string): string[] {
  const matches: string[] = [];
  try {
    for (let index = 0; index < sessionStorage.length; index++) {
      const name = sessionStorage.key(index);
      if (!name || !name.startsWith(LEGACY_PREFIX)) continue;
      try {
        const parsed: unknown = JSON.parse(name.slice(LEGACY_PREFIX.length));
        if (Array.isArray(parsed) && parsed.length === 2 && parsed[1] === part) {
          matches.push(name);
        }
      } catch {
        // Ignore malformed legacy entries.
      }
    }
  } catch {
    return [];
  }
  return matches;
}

function clearLegacyKeys(keys: readonly string[]) {
  for (const name of keys) {
    try {
      sessionStorage.removeItem(name);
    } catch {
      // Best-effort cleanup.
    }
  }
}

function read(part: string): unknown {
  try {
    const serialized = sessionStorage.getItem(key(part));
    if (serialized !== null) return JSON.parse(serialized);
  } catch {
    return null;
  }
  const legacy = legacyKeysFor(part);
  if (legacy.length === 0) return null;
  let migrated: unknown = null;
  for (const name of legacy) {
    try {
      const raw = sessionStorage.getItem(name);
      if (raw !== null) {
        migrated = JSON.parse(raw);
        break;
      }
    } catch {
      // Try next matching legacy key.
    }
  }
  clearLegacyKeys(legacy);
  if (migrated !== null) {
    try {
      sessionStorage.setItem(key(part), JSON.stringify(migrated));
    } catch {
      // Ignore quota failures during one-shot migration.
    }
  }
  return migrated;
}

export function remember(part: string, data: unknown): boolean {
  try {
    sessionStorage.setItem(key(part), JSON.stringify(data));
    clearLegacyKeys(legacyKeysFor(part));
    return true;
  } catch { return false; }
}

export function forget(part: string): void {
  try {
    sessionStorage.removeItem(key(part));
    clearLegacyKeys(legacyKeysFor(part));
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

/** One-shot in-tab handoff written only when the user explicitly requests "Reconnect & reapply drafts". */
export function saveReconnectDrafts(drafts: ReconnectDraftMap, now = Date.now()): boolean {
  try {
    const envelope: ReconnectEnvelope = { savedAt: now, drafts };
    sessionStorage.setItem(RECONNECT_DRAFTS_KEY, JSON.stringify(envelope));
    return true;
  } catch {
    return false;
  }
}

export function clearReconnectDrafts(): void {
  try {
    sessionStorage.removeItem(RECONNECT_DRAFTS_KEY);
  } catch {
    // Best-effort cleanup.
  }
}

function readReconnectEnvelope(now = Date.now()): ReconnectEnvelope | null {
  try {
    const raw = sessionStorage.getItem(RECONNECT_DRAFTS_KEY);
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      clearReconnectDrafts();
      return null;
    }
    const candidate = parsed as Record<string, unknown>;
    const savedAt = candidate.savedAt;
    const drafts = candidate.drafts;
    if (
      typeof savedAt !== "number" ||
      !Number.isFinite(savedAt) ||
      now - savedAt > RECONNECT_DRAFT_TTL_MS ||
      savedAt - now > 60_000 ||
      !drafts ||
      typeof drafts !== "object" ||
      Array.isArray(drafts)
    ) {
      clearReconnectDrafts();
      return null;
    }
    return { savedAt, drafts: drafts as ReconnectDraftMap };
  } catch {
    clearReconnectDrafts();
    return null;
  }
}

export function purgeExpiredReconnectDrafts(now = Date.now()): void {
  readReconnectEnvelope(now);
}

export function forgetReconnectDrafts(id: string): void {
  const envelope = readReconnectEnvelope();
  if (!envelope || !(id in envelope.drafts)) return;
  delete envelope.drafts[id];
  if (Object.keys(envelope.drafts).length === 0) {
    clearReconnectDrafts();
    return;
  }
  try {
    sessionStorage.setItem(RECONNECT_DRAFTS_KEY, JSON.stringify(envelope));
  } catch {
    clearReconnectDrafts();
  }
}

export function takeReconnectDrafts(id: string, now = Date.now()): SavedTab[] {
  const envelope = readReconnectEnvelope(now);
  if (!envelope) return [];
  const entries = envelope.drafts[id];
  if (!Array.isArray(entries)) return [];
  delete envelope.drafts[id];
  if (Object.keys(envelope.drafts).length === 0) {
    clearReconnectDrafts();
  } else {
    try {
      sessionStorage.setItem(RECONNECT_DRAFTS_KEY, JSON.stringify(envelope));
    } catch {
      clearReconnectDrafts();
    }
  }
  // Never truncate explicitly user-approved reconnect drafts; preserve every staged file.
  const tabs: SavedTab[] = [];
  for (const item of entries as unknown[]) {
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
