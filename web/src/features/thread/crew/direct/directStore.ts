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
}

const state: DirectStoreState = { drafts: {}, failures: {} };
const listeners = new Set<() => void>();
const EMPTY_FAILURES: readonly DirectFailure[] = [];

function emit(): void {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function getDirectDraft(key: string): string {
  return state.drafts[key] ?? "";
}

export function setDirectDraft(key: string, text: string): void {
  const next = text;
  if ((state.drafts[key] ?? "") === next) return;
  if (next) state.drafts[key] = next;
  else delete state.drafts[key];
  emit();
}

export function directFailureKey(threadId: string, botId: string): string {
  return threadId + ":" + botId;
}

export function getDirectFailures(key: string): readonly DirectFailure[] {
  return state.failures[key] ?? EMPTY_FAILURES;
}

export function addDirectFailure(key: string, failure: DirectFailure): void {
  const list = (state.failures[key] ?? []).filter((entry) => entry.key !== failure.key);
  state.failures[key] = [...list, failure];
  emit();
}

export function removeDirectFailure(key: string, failureKey: string): void {
  const list = state.failures[key];
  if (!list) return;
  const next = list.filter((entry) => entry.key !== failureKey);
  if (next.length === list.length) return;
  if (next.length > 0) state.failures[key] = next;
  else delete state.failures[key];
  emit();
}

export function clearDirectStoreForTest(): void {
  for (const key of Object.keys(state.drafts)) delete state.drafts[key];
  for (const key of Object.keys(state.failures)) delete state.failures[key];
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
