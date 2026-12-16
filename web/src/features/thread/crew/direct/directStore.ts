import { useSyncExternalStore } from "react";
import type { DirectBotAction } from "../../../../generated/DirectBotAction";
import type { DirectRecipient } from "./directModel";

export interface DirectFailure {
  key: string;
  clientMessageId: string;
  text: string;
  action: DirectBotAction;
  status: "declined" | "uncertain" | "error";
  reason: string | null;
  /** same-id retries the durable record (declined or an unanswered request); new-id sends a fresh message. */
  retry: "same-id" | "new-id";
}

interface DirectStoreState {
  drafts: Record<string, string>;
  failures: Record<string, DirectFailure[]>;
  /** In-progress edits of queued messages, keyed by durable message id. */
  queueEdits: Record<string, string>;
}

/**
 * Versioned localStorage key for this viewer's direct/bot composer drafts and failed sends. Each
 * entry keeps the full isolation key (project, parent thread, recipient, bot, worker session,
 * attempt), so restoring never leaks a draft to another thread, bot, session or recipient.
 * Optional e entries keep an in-progress edit of a queued message under its durable message id.
 */
export const DIRECT_DRAFT_STORE_KEY = "orbyn.crew.directDrafts.v1";
const STORE_VERSION = 1;
const MAX_KEYS = 100;
const MAX_KEY = 320;
const MAX_TEXT = 100_000;
const MAX_REASON = 400;
const MAX_CLIENT_ID = 120;
const MAX_FAILURES_PER_KEY = 20;
const MAX_STORED_BYTES = 512_000;

const ACTIONS: readonly DirectBotAction[] = ["send", "queue", "steer", "continue"];
const STATUSES: readonly DirectFailure["status"][] = ["declined", "uncertain", "error"];
const RETRIES: readonly DirectFailure["retry"][] = ["same-id", "new-id"];
// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u0008\u000b-\u001f\u007f]/;

const state: DirectStoreState = { drafts: {}, failures: {}, queueEdits: {} };
const listeners = new Set<() => void>();
const EMPTY_FAILURES: readonly DirectFailure[] = [];
let loaded = false;

function emit(): void {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The one place browser storage is touched; blocked, full or private storage stays a no-op. */
const storage = {
  read(): string | null {
    try {
      return window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY);
    } catch {
      return null;
    }
  },
  write(value: string | null): void {
    try {
      if (value === null) window.localStorage.removeItem(DIRECT_DRAFT_STORE_KEY);
      else window.localStorage.setItem(DIRECT_DRAFT_STORE_KEY, value);
    } catch {
      // The draft lasts for this page session only.
    }
  },
};

const keyFits = (value: unknown): value is string =>
  typeof value === "string" && value.length > 0 && value.length <= MAX_KEY && !CONTROL.test(value);
const textFits = (value: unknown): value is string =>
  typeof value === "string" && value.length <= MAX_TEXT && !CONTROL.test(value);
const isAction = (value: unknown): value is DirectBotAction =>
  typeof value === "string" && (ACTIONS as readonly string[]).includes(value);
const isStatus = (value: unknown): value is DirectFailure["status"] =>
  typeof value === "string" && (STATUSES as readonly string[]).includes(value);
const isRetry = (value: unknown): value is DirectFailure["retry"] =>
  typeof value === "string" && (RETRIES as readonly string[]).includes(value);

/** Reads one stored failure; anything not in the expected shape is dropped, never repaired. */
function readFailure(raw: unknown): DirectFailure | null {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  if (!keyFits(entry.key) || !textFits(entry.text)) return null;
  if (typeof entry.clientMessageId !== "string" || entry.clientMessageId.length === 0 || entry.clientMessageId.length > MAX_CLIENT_ID) return null;
  if (!isAction(entry.action) || !isStatus(entry.status) || !isRetry(entry.retry)) return null;
  const reason = entry.reason;
  if (!(reason === null || (typeof reason === "string" && reason.length <= MAX_REASON))) return null;
  return {
    key: entry.key,
    clientMessageId: entry.clientMessageId,
    text: entry.text,
    action: entry.action,
    status: entry.status,
    reason,
    retry: entry.retry,
  };
}

/** Reads the stored table once. Wrong versions, malformed JSON and invalid entries are dropped whole. */
function load(): void {
  if (loaded) return;
  loaded = true;
  const raw = storage.read();
  if (raw === null) return;
  try {
    const data: unknown = JSON.parse(raw);
    if (typeof data !== "object" || data === null || Array.isArray(data)) return;
    const version = (data as { v?: unknown }).v;
    if (version !== STORE_VERSION) return;
    const drafts = (data as { d?: unknown }).d;
    if (typeof drafts === "object" && drafts !== null && !Array.isArray(drafts)) {
      const keys: string[] = [];
      for (const [key, value] of Object.entries(drafts)) {
        if (!keyFits(key) || !textFits(value) || value === "") continue;
        state.drafts[key] = value;
        keys.push(key);
      }
      for (const key of keys.slice(0, Math.max(0, keys.length - MAX_KEYS))) delete state.drafts[key];
    }
    const queueEdits = (data as { e?: unknown }).e;
    if (typeof queueEdits === "object" && queueEdits !== null && !Array.isArray(queueEdits)) {
      const keys: string[] = [];
      for (const [key, value] of Object.entries(queueEdits)) {
        if (!keyFits(key) || !textFits(value) || value === "") continue;
        state.queueEdits[key] = value;
        keys.push(key);
      }
      for (const key of keys.slice(0, Math.max(0, keys.length - MAX_KEYS))) delete state.queueEdits[key];
    }
    const failures = (data as { f?: unknown }).f;
    if (typeof failures === "object" && failures !== null && !Array.isArray(failures)) {
      const keys: string[] = [];
      for (const [key, list] of Object.entries(failures)) {
        if (!keyFits(key) || !Array.isArray(list)) continue;
        const kept = list.map(readFailure).filter((entry): entry is DirectFailure => entry !== null).slice(-MAX_FAILURES_PER_KEY);
        if (kept.length === 0) continue;
        state.failures[key] = kept;
        keys.push(key);
      }
      for (const key of keys.slice(0, Math.max(0, keys.length - MAX_KEYS))) delete state.failures[key];
    }
  } catch {
    // Not JSON: discard.
  }
}

/** Writes the bounded table: key caps, per-key failure caps and a total byte cap, oldest dropped first. */
function save(): void {
  const drafts: Record<string, string> = {};
  for (const [key, value] of Object.entries(state.drafts)) {
    if (keyFits(key) && textFits(value) && value !== "") drafts[key] = value;
  }
  for (const key of Object.keys(drafts).slice(0, Math.max(0, Object.keys(drafts).length - MAX_KEYS))) delete drafts[key];
  const edits: Record<string, string> = {};
  for (const [key, value] of Object.entries(state.queueEdits)) {
    if (keyFits(key) && textFits(value) && value !== "") edits[key] = value;
  }
  for (const key of Object.keys(edits).slice(0, Math.max(0, Object.keys(edits).length - MAX_KEYS))) delete edits[key];
  const failures: Record<string, DirectFailure[]> = {};
  for (const [key, list] of Object.entries(state.failures)) {
    if (!keyFits(key)) continue;
    const kept = list.map(readFailure).filter((entry): entry is DirectFailure => entry !== null).slice(-MAX_FAILURES_PER_KEY);
    if (kept.length > 0) failures[key] = kept;
  }
  for (const key of Object.keys(failures).slice(0, Math.max(0, Object.keys(failures).length - MAX_KEYS))) delete failures[key];
  const encode = () => JSON.stringify({ v: STORE_VERSION, d: drafts, f: failures, e: edits });
  let text = encode();
  const draftKeys = Object.keys(drafts);
  while (text.length > MAX_STORED_BYTES && draftKeys.length > 0) {
    delete drafts[draftKeys.shift() as string];
    text = encode();
  }
  const editKeys = Object.keys(edits);
  while (text.length > MAX_STORED_BYTES && editKeys.length > 0) {
    delete edits[editKeys.shift() as string];
    text = encode();
  }
  const failureKeys = Object.keys(failures);
  while (text.length > MAX_STORED_BYTES && failureKeys.length > 0) {
    delete failures[failureKeys.shift() as string];
    text = encode();
  }
  const empty = Object.keys(drafts).length === 0 && Object.keys(failures).length === 0 && Object.keys(edits).length === 0;
  storage.write(empty ? null : text);
}

export function getDirectDraft(key: string): string {
  load();
  return state.drafts[key] ?? "";
}

export function setDirectDraft(key: string, text: string): void {
  load();
  const next = text;
  if ((state.drafts[key] ?? "") === next) return;
  if (next) state.drafts[key] = next;
  else delete state.drafts[key];
  save();
  emit();
}

export function directFailureKey(threadId: string, botId: string): string {
  return threadId + ":" + botId;
}

/** The persisted in-progress edit for one queued message, or "" when none was kept. */
export function getQueueEdit(messageId: string): string {
  load();
  return state.queueEdits[messageId] ?? "";
}

/** Keeps an in-progress edit of a queued message on this device until Save or Cancel clears it. */
export function setQueueEdit(messageId: string, text: string): void {
  load();
  if (!keyFits(messageId) || !textFits(text)) return;
  if ((state.queueEdits[messageId] ?? "") === text) return;
  if (text) state.queueEdits[messageId] = text;
  else delete state.queueEdits[messageId];
  save();
  emit();
}

export function clearQueueEdit(messageId: string): void {
  load();
  if (!(messageId in state.queueEdits)) return;
  delete state.queueEdits[messageId];
  save();
  emit();
}

export function getDirectFailures(key: string): readonly DirectFailure[] {
  load();
  return state.failures[key] ?? EMPTY_FAILURES;
}

export function addDirectFailure(key: string, failure: DirectFailure): void {
  load();
  const list = (state.failures[key] ?? []).filter((entry) => entry.key !== failure.key);
  state.failures[key] = [...list, failure];
  save();
  emit();
}

export function removeDirectFailure(key: string, failureKey: string): void {
  load();
  const list = state.failures[key];
  if (!list) return;
  const next = list.filter((entry) => entry.key !== failureKey);
  if (next.length === list.length) return;
  if (next.length > 0) state.failures[key] = next;
  else delete state.failures[key];
  save();
  emit();
}

/** Test support: clears memory and the stored table so each test starts clean. */
export function clearDirectStoreForTest(): void {
  for (const key of Object.keys(state.drafts)) delete state.drafts[key];
  for (const key of Object.keys(state.failures)) delete state.failures[key];
  for (const key of Object.keys(state.queueEdits)) delete state.queueEdits[key];
  storage.write(null);
  loaded = true;
  emit();
}

/** Test support: re-reads the stored table into empty memory, as a page reload would. */
export function reloadDirectStoreForTest(): void {
  for (const key of Object.keys(state.drafts)) delete state.drafts[key];
  for (const key of Object.keys(state.failures)) delete state.failures[key];
  for (const key of Object.keys(state.queueEdits)) delete state.queueEdits[key];
  loaded = false;
  load();
  emit();
}

export function useDirectDraft(key: string): [string, (text: string) => void] {
  const value = useSyncExternalStore(subscribe, () => getDirectDraft(key), () => getDirectDraft(key));
  return [value, (text: string) => setDirectDraft(key, text)];
}

export function useDirectFailures(key: string): readonly DirectFailure[] {
  return useSyncExternalStore(subscribe, () => getDirectFailures(key), () => getDirectFailures(key));
}

/** Re-exported for callers that only need the key type. */
export type { DirectRecipient };
