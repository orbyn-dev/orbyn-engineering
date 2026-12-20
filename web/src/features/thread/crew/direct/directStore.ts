import { useSyncExternalStore } from "react";
import type { DirectBotAction } from "../../../../generated/DirectBotAction";
import { newClientMessageId, type DirectRecipient } from "./directModel";
import type { DirectAttachmentMeta } from "./attachments/directAttachments";

export interface DirectFailure {
  key: string;
  clientMessageId: string;
  text: string;
  action: DirectBotAction;
  status: "declined" | "uncertain" | "error";
  reason: string | null;
  /** W10's record-derived failure code, when the service sent one; absent on old rows. */
  reasonCode?: string | null;
  /** same-id retries the durable record (declined or an unanswered request); new-id sends a fresh message. */
  retry: "same-id" | "new-id";
  /** The typed draft of a quoted send, so a failed/retried quote restores text without duplicating the quote block. */
  typed?: string;
  /** Attachment ids sent with a failed message, so Retry sends the same references under the same client id. */
  attachmentIds?: string[];
  /** Metadata for the failed message's attachments, for honest chips on the failure row. */
  attachments?: DirectAttachmentMeta[];
}

/** One quoted bot reply attached to a bot's direct draft; the author is the replied-to bot, the key names the target. */
export interface DirectQuote {
  authorId: string;
  authorName: string;
  authorRole: string | null;
  /** Reply timestamp (ISO); displayed as local HH:MM and never assumed current. */
  at: string;
  /** One-line excerpt of the reply, already bounded by the quote helper. */
  text: string;
}

export interface ScopedEdit {
  id: string;
  draftKey: string;
  text: string;
  version: string;
  locked: boolean;
}

interface DirectStoreState {
  drafts: Record<string, string>;
  failures: Record<string, DirectFailure[]>;
  /** Legacy strings have no proven destination. Keep them apart from versioned bot edits. */
  queueEdits: Record<string, string | ScopedEdit>;
  /** Quoted replies, keyed by project + parent thread + recipient + target bot (not a typed-text key). */
  quotes: Record<string, DirectQuote>;
  /** Uploaded attachments kept beside one recipient draft, keyed by project + parent thread + recipient + bot. */
  attachments: Record<string, DirectAttachmentMeta[]>;
}

/**
 * Versioned localStorage key for this viewer's direct/bot composer drafts and failed sends. Each
 * entry keeps the full isolation key (project, parent thread, recipient, bot, worker session,
 * attempt), so restoring never leaks a draft to another thread, bot, session or recipient.
 * Optional e entries keep an in-progress edit of a queued message under its durable message id; optional q
 * entries keep one quoted bot reply beside that bot's direct draft (project, parent thread, recipient, bot).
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
const MAX_QUOTE_TEXT = 4_000;
const MAX_QUOTE_FIELD = 200;
const MAX_ATTACHMENTS_PER_KEY = 100;
const MAX_ATTACHMENT_NAME = 240;
const MAX_ATTACHMENT_MIME = 160;
const MAX_ATTACHMENT_ID = 200;

const ACTIONS: readonly DirectBotAction[] = ["send", "queue", "steer", "continue"];
const STATUSES: readonly DirectFailure["status"][] = ["declined", "uncertain", "error"];
const RETRIES: readonly DirectFailure["retry"][] = ["same-id", "new-id"];
// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u0008\u000b-\u001f\u007f]/;

const state: DirectStoreState = { drafts: {}, failures: {}, queueEdits: {}, quotes: {}, attachments: {} };
const EMPTY_ATTACHMENTS: readonly DirectAttachmentMeta[] = [];
const listeners = new Set<() => void>();
const EMPTY_FAILURES: readonly DirectFailure[] = [];
/** Transient focus requests for a bot's direct composer after a quote lands; never persisted. */
const focusRequests = new Map<string, number>();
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
  const reasonCode = entry.reasonCode;
  if (!(reasonCode === undefined || reasonCode === null || (typeof reasonCode === "string" && reasonCode.length <= 64))) return null;
  const typed = entry.typed;
  if (!(typed === undefined || textFits(typed))) return null;
  const attachmentIds = entry.attachmentIds;
  if (!(attachmentIds === undefined || (Array.isArray(attachmentIds) && attachmentIds.every((id) => fieldFits(id, MAX_ATTACHMENT_ID)) && attachmentIds.length <= MAX_ATTACHMENTS_PER_KEY))) return null;
  const attachments = entry.attachments === undefined ? undefined : readAttachmentList(entry.attachments);
  if (entry.attachments !== undefined && attachments!.length !== (Array.isArray(entry.attachments) ? entry.attachments.length : -1)) return null;
  return {
    key: entry.key,
    clientMessageId: entry.clientMessageId,
    text: entry.text,
    action: entry.action,
    status: entry.status,
    reason,
    ...(reasonCode === undefined || reasonCode === null ? {} : { reasonCode }),
    retry: entry.retry,
    ...(typed === undefined ? {} : { typed }),
    ...(attachmentIds === undefined ? {} : { attachmentIds }),
    ...(attachments === undefined ? {} : { attachments }),
  };
}

const fieldFits = (value: unknown, max: number): value is string =>
  typeof value === "string" && value.length > 0 && value.length <= max && !CONTROL.test(value);

/** Reads one stored attachment reference; anything not in the expected shape is dropped, never repaired. */
function readAttachmentMeta(raw: unknown): DirectAttachmentMeta | null {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  if (!fieldFits(entry.id, MAX_ATTACHMENT_ID) || !fieldFits(entry.name, MAX_ATTACHMENT_NAME)) return null;
  if (typeof entry.mime !== "string" || entry.mime.length > MAX_ATTACHMENT_MIME || CONTROL.test(entry.mime)) return null;
  if (typeof entry.size !== "number" || !Number.isFinite(entry.size) || entry.size < 0) return null;
  if (!(entry.kind === undefined || entry.kind === "file" || entry.kind === "image")) return null;
  // Older local drafts predate W2's kind snapshot; derive it from the mime so the generated shape holds.
  const kind: "file" | "image" = entry.kind ?? (entry.mime.startsWith("image/") ? "image" : "file");
  return { id: entry.id, name: entry.name, mime: entry.mime, size: entry.size, kind };
}

function readAttachmentList(raw: unknown): DirectAttachmentMeta[] {
  if (!Array.isArray(raw)) return [];
  return raw.map(readAttachmentMeta).filter((entry): entry is DirectAttachmentMeta => entry !== null).slice(0, MAX_ATTACHMENTS_PER_KEY);
}

/** Reads one stored quote; anything not in the expected shape is dropped, never repaired. */
function readQuote(raw: unknown): DirectQuote | null {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  if (!fieldFits(entry.authorId, MAX_QUOTE_FIELD) || !fieldFits(entry.authorName, MAX_QUOTE_FIELD)) return null;
  if (!(entry.authorRole === null || (entry.authorRole === undefined || fieldFits(entry.authorRole, MAX_QUOTE_FIELD)))) return null;
  if (!fieldFits(entry.at, MAX_QUOTE_FIELD) || !textFits(entry.text) || entry.text === "" || entry.text.length > MAX_QUOTE_TEXT) return null;
  return {
    authorId: entry.authorId,
    authorName: entry.authorName,
    authorRole: entry.authorRole ?? null,
    at: entry.at,
    text: entry.text,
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
        if (!keyFits(key)) continue;
        if (textFits(value) && value) state.queueEdits[key] = value;
        else if (value && typeof value === "object") {
          const edit = value as Partial<ScopedEdit>;
          if (!keyFits(edit.id) || !keyFits(edit.draftKey) || !textFits(edit.text) || !edit.text ||
              edit.version !== key || typeof edit.locked !== "boolean") continue;
          state.queueEdits[key] = { id: edit.id, draftKey: edit.draftKey, text: edit.text, version: key, locked: edit.locked };
        } else continue;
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
    const quotes = (data as { q?: unknown }).q;
    if (typeof quotes === "object" && quotes !== null && !Array.isArray(quotes)) {
      const keys: string[] = [];
      for (const [key, value] of Object.entries(quotes)) {
        if (!keyFits(key)) continue;
        const quote = readQuote(value);
        if (!quote) continue;
        state.quotes[key] = quote;
        keys.push(key);
      }
      for (const key of keys.slice(0, Math.max(0, keys.length - MAX_KEYS))) delete state.quotes[key];
    }
    const attachments = (data as { a?: unknown }).a;
    if (typeof attachments === "object" && attachments !== null && !Array.isArray(attachments)) {
      const keys: string[] = [];
      for (const [key, value] of Object.entries(attachments)) {
        if (!keyFits(key)) continue;
        const metas = readAttachmentList(value);
        if (metas.length === 0) continue;
        state.attachments[key] = metas;
        keys.push(key);
      }
      for (const key of keys.slice(0, Math.max(0, keys.length - MAX_KEYS))) delete state.attachments[key];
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
  const edits: DirectStoreState["queueEdits"] = {};
  for (const [key, value] of Object.entries(state.queueEdits)) {
    edits[key] = value;
  }
  for (const key of Object.keys(edits).slice(0, Math.max(0, Object.keys(edits).length - MAX_KEYS))) delete edits[key];
  const failures: Record<string, DirectFailure[]> = {};
  for (const [key, list] of Object.entries(state.failures)) {
    if (!keyFits(key)) continue;
    const kept = list.map(readFailure).filter((entry): entry is DirectFailure => entry !== null).slice(-MAX_FAILURES_PER_KEY);
    if (kept.length > 0) failures[key] = kept;
  }
  for (const key of Object.keys(failures).slice(0, Math.max(0, Object.keys(failures).length - MAX_KEYS))) delete failures[key];
  const quotes: Record<string, DirectQuote> = {};
  for (const [key, quote] of Object.entries(state.quotes)) {
    if (keyFits(key) && readQuote(quote)) quotes[key] = quote;
  }
  for (const key of Object.keys(quotes).slice(0, Math.max(0, Object.keys(quotes).length - MAX_KEYS))) delete quotes[key];
  const attachments: Record<string, DirectAttachmentMeta[]> = {};
  for (const [key, list] of Object.entries(state.attachments)) {
    if (!keyFits(key)) continue;
    const kept = readAttachmentList(list);
    if (kept.length > 0) attachments[key] = kept;
  }
  for (const key of Object.keys(attachments).slice(0, Math.max(0, Object.keys(attachments).length - MAX_KEYS))) delete attachments[key];
  const encode = () => JSON.stringify({ v: STORE_VERSION, d: drafts, f: failures, e: edits, q: quotes, a: attachments });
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
  const quoteKeys = Object.keys(quotes);
  while (text.length > MAX_STORED_BYTES && quoteKeys.length > 0) {
    delete quotes[quoteKeys.shift() as string];
    text = encode();
  }
  const attachmentKeys = Object.keys(attachments);
  while (text.length > MAX_STORED_BYTES && attachmentKeys.length > 0) {
    delete attachments[attachmentKeys.shift() as string];
    text = encode();
  }
  const empty = Object.keys(drafts).length === 0 && Object.keys(failures).length === 0 && Object.keys(edits).length === 0 && Object.keys(quotes).length === 0 && Object.keys(attachments).length === 0;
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
  const value = state.queueEdits[messageId];
  return typeof value === "string" ? value : "";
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

export function useScopedEdits(draftKey: string): ScopedEdit[] {
  const snapshot = () => { load(); return state.queueEdits; };
  const edits = useSyncExternalStore(subscribe, snapshot, snapshot);
  return Object.values(edits).filter((edit): edit is ScopedEdit => typeof edit !== "string" && edit.draftKey === draftKey);
}

export function currentEdit(draftKey: string, id: string): ScopedEdit | undefined {
  load();
  return Object.values(state.queueEdits).find((edit): edit is ScopedEdit =>
    typeof edit !== "string" && !edit.locked && edit.draftKey === draftKey && edit.id === id);
}

export function writeEdit(draftKey: string, id: string, text: string) {
  if (!keyFits(draftKey) || !keyFits(id) || !textFits(text)) return;
  const prior = currentEdit(draftKey, id);
  const next = { ...state.queueEdits };
  if (prior) delete next[prior.version];
  const edit = text ? { id, draftKey, text, version: newClientMessageId(), locked: false } : undefined;
  if (edit) next[edit.version] = edit;
  state.queueEdits = next;
  save();
  emit();
  return edit;
}

// A newer edit may have the same text after remount. Only settle the submitted version.
export function settleEdit(edit: ScopedEdit | undefined, recover = false): boolean {
  if (!edit) return false;
  load();
  const current = state.queueEdits[edit.version];
  if (!current || typeof current === "string" || current.draftKey !== edit.draftKey || current.id !== edit.id ||
      current.text !== edit.text || current.locked !== edit.locked) return false;
  const move = recover && !getDirectDraft(edit.draftKey);
  const next = { ...state.queueEdits };
  if (recover && !move) next[edit.version] = { ...edit, locked: true };
  else delete next[edit.version];
  state.queueEdits = next;
  if (move) state.drafts[edit.draftKey] = edit.text;
  save();
  emit();
  return move;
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

/** Uploaded attachments kept beside one recipient draft (metadata only; bytes stay on the service). */
export function getDirectAttachments(key: string): readonly DirectAttachmentMeta[] {
  load();
  return state.attachments[key] ?? EMPTY_ATTACHMENTS;
}

/** Replaces the kept attachments for one recipient draft; an empty list clears only that key. */
export function setDirectAttachments(key: string, metas: readonly DirectAttachmentMeta[]): void {
  load();
  if (!keyFits(key)) return;
  const kept = metas.map(readAttachmentMeta).filter((entry): entry is DirectAttachmentMeta => entry !== null).slice(0, MAX_ATTACHMENTS_PER_KEY);
  const current = state.attachments[key] ?? [];
  if (current.length === kept.length && current.every((entry, index) => {
    const next = kept[index];
    return next !== undefined && entry.id === next.id && entry.name === next.name && entry.mime === next.mime && entry.size === next.size && entry.kind === next.kind;
  })) return;
  if (kept.length > 0) state.attachments[key] = kept;
  else delete state.attachments[key];
  save();
  emit();
}

export function useDirectAttachments(key: string): readonly DirectAttachmentMeta[] {
  return useSyncExternalStore(subscribe, () => getDirectAttachments(key), () => getDirectAttachments(key));
}

/** Test support: clears memory and the stored table so each test starts clean. */
export function clearDirectStoreForTest(): void {
  for (const key of Object.keys(state.drafts)) delete state.drafts[key];
  for (const key of Object.keys(state.failures)) delete state.failures[key];
  for (const key of Object.keys(state.queueEdits)) delete state.queueEdits[key];
  for (const key of Object.keys(state.quotes)) delete state.quotes[key];
  for (const key of Object.keys(state.attachments)) delete state.attachments[key];
  focusRequests.clear();
  storage.write(null);
  loaded = true;
  emit();
}

/** Test support: re-reads the stored table into empty memory, as a page reload would. */
export function reloadDirectStoreForTest(): void {
  for (const key of Object.keys(state.drafts)) delete state.drafts[key];
  for (const key of Object.keys(state.failures)) delete state.failures[key];
  for (const key of Object.keys(state.queueEdits)) delete state.queueEdits[key];
  for (const key of Object.keys(state.quotes)) delete state.quotes[key];
  for (const key of Object.keys(state.attachments)) delete state.attachments[key];
  loaded = false;
  load();
  emit();
}

/** The quote kept beside one bot's direct draft, or null. */
export function getDirectQuote(key: string): DirectQuote | null {
  load();
  return state.quotes[key] ?? null;
}

/** Keeps or clears one addressed quote beside its draft; the typed draft itself is untouched. */
export function setDirectQuote(key: string, quote: DirectQuote | null): void {
  load();
  if (quote === null) {
    if (!(key in state.quotes)) return;
    delete state.quotes[key];
  } else {
    if (!keyFits(key) || !readQuote(quote)) return;
    const current = state.quotes[key];
    if (current && current.authorId === quote.authorId && current.authorName === quote.authorName
      && current.authorRole === quote.authorRole && current.at === quote.at && current.text === quote.text) return;
    state.quotes[key] = quote;
  }
  save();
  emit();
}

export function useDirectQuote(key: string): [DirectQuote | null, (quote: DirectQuote | null) => void] {
  const value = useSyncExternalStore(subscribe, () => getDirectQuote(key), () => getDirectQuote(key));
  return [value, (quote: DirectQuote | null) => setDirectQuote(key, quote)];
}

/** Transient focus handoff: after a quote lands, that bot's direct composer takes focus (never on load). */
export function directFocusKey(parentThreadId: string, botId: string): string {
  return parentThreadId + "|focus|" + botId;
}

export function requestDirectComposerFocus(parentThreadId: string, botId: string): void {
  if (!keyFits(parentThreadId) || !keyFits(botId)) return;
  const key = directFocusKey(parentThreadId, botId);
  focusRequests.set(key, (focusRequests.get(key) ?? 0) + 1);
  emit();
}

export function useDirectComposerFocus(parentThreadId: string, botId: string): number {
  const key = directFocusKey(parentThreadId, botId);
  return useSyncExternalStore(subscribe, () => focusRequests.get(key) ?? 0, () => 0);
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
