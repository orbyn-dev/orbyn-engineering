import { useCallback, useEffect } from "react";
import { create } from "zustand";
import { pullsApi } from "../../api/pulls";
import type { DismissLinkSuggestion } from "../../generated/DismissLinkSuggestion";
import type { ThreadLinkSuggestion } from "../../generated/ThreadLinkSuggestion";
import type { TrackerKind } from "../../generated/TrackerKind";

interface Entry {
  items: ThreadLinkSuggestion[];
  loaded: boolean;
}

interface LinkSuggestionsStore {
  byThread: Record<string, Entry>;
}

const EMPTY: ThreadLinkSuggestion[] = [];
const useStore = create<LinkSuggestionsStore>(() => ({ byThread: {} }));
const inflight = new Map<string, Promise<void>>();
const versions = new Map<string, number>();

export function resetLinkSuggestions(): void {
  inflight.clear();
  versions.clear();
  useStore.setState({ byThread: {} });
}

function sameSuggestion(a: Pick<ThreadLinkSuggestion, "kind" | "target_key">, b: Pick<ThreadLinkSuggestion, "kind" | "target_key">): boolean {
  return a.kind === b.kind && a.target_key.toLowerCase() === b.target_key.toLowerCase();
}

export function loadLinkSuggestions(threadId: string, force = false): Promise<void> {
  if (!force) {
    const existing = inflight.get(threadId);
    if (existing) return existing;
  }
  const nextVersion = (versions.get(threadId) ?? 0) + 1;
  versions.set(threadId, nextVersion);
  const done = pullsApi.linkSuggestions(threadId).then(
    (rows) => {
      if (versions.get(threadId) !== nextVersion) return;
      const items = Array.isArray(rows) ? rows : [];
      useStore.setState((state) => ({ byThread: { ...state.byThread, [threadId]: { items, loaded: true } } }));
    },
    () => {
      if (versions.get(threadId) !== nextVersion) return;
      useStore.setState((state) => ({
        byThread: { ...state.byThread, [threadId]: state.byThread[threadId] ?? { items: [], loaded: true } },
      }));
    },
  ).finally(() => {
    if (inflight.get(threadId) === done) inflight.delete(threadId);
  });
  inflight.set(threadId, done);
  return done;
}

export async function dismissLinkSuggestion(threadId: string, body: DismissLinkSuggestion): Promise<void> {
  const prev = useStore.getState().byThread[threadId];
  if (prev) {
    useStore.setState((state) => ({
      byThread: {
        ...state.byThread,
        [threadId]: { ...prev, items: prev.items.filter((item) => !sameSuggestion(item, body)) },
      },
    }));
  }
  try {
    await pullsApi.dismissLinkSuggestion(threadId, body);
  } catch (failure) {
    if (prev) {
      useStore.setState((state) => ({ byThread: { ...state.byThread, [threadId]: prev } }));
    }
    throw failure;
  }
}

/** Shared hook for unlinked PR and issue suggestions observed during a thread's runs. */
export function useThreadLinkSuggestions(threadId: string): {
  suggestions: ThreadLinkSuggestion[];
  loaded: boolean;
  reload(): Promise<void>;
  dismiss(body: DismissLinkSuggestion): Promise<void>;
} {
  const entry = useStore((state) => state.byThread[threadId]);
  useEffect(() => {
    if (!entry?.loaded) void loadLinkSuggestions(threadId);
  }, [threadId, entry?.loaded]);
  const reload = useCallback(() => loadLinkSuggestions(threadId, true), [threadId]);
  const dismiss = useCallback((body: DismissLinkSuggestion) => dismissLinkSuggestion(threadId, body), [threadId]);
  return {
    suggestions: entry?.items ?? EMPTY,
    loaded: entry?.loaded === true,
    reload,
    dismiss,
  };
}

/** Short human label for a suggestion chip, e.g. `#3258` from `orbyn-dev/orbyn-engineering#3258`. */
export function suggestionShortLabel(suggestion: Pick<ThreadLinkSuggestion, "kind" | "target_key" | "url">): string {
  const key = suggestion.target_key.trim();
  const hash = key.lastIndexOf("#");
  if (hash >= 0 && hash < key.length - 1) {
    const suffix = key.slice(hash + 1);
    const isGitLabMr = suggestion.kind === "pull" && suggestion.url.includes("/-/merge_requests/");
    return `${isGitLabMr ? "!" : "#"}${suffix}`;
  }
  return key;
}

/** Pull request number extracted from a `"pull"` suggestion, or `null` when not a positive integer. */
export function parsePullSuggestionNumber(suggestion: Pick<ThreadLinkSuggestion, "target_key" | "url">): number | null {
  const key = suggestion.target_key.trim();
  const hash = key.lastIndexOf("#");
  const raw = hash >= 0 ? key.slice(hash + 1) : key;
  const fromKey = Number(/^\d{1,16}$/.exec(raw)?.[0]);
  if (Number.isSafeInteger(fromKey) && fromKey > 0) return fromKey;
  const fromUrl = Number(/\/(\d{1,16})\/?$/.exec(suggestion.url)?.[1]);
  return Number.isSafeInteger(fromUrl) && fromUrl > 0 ? fromUrl : null;
}

/** Scope, key and inferred tracker extracted from an `"issue"` suggestion. */
export function parseIssueSuggestion(suggestion: Pick<ThreadLinkSuggestion, "target_key" | "url">): {
  scope: string | null;
  key: string;
  inferredTracker: TrackerKind | null;
} {
  const trimmed = suggestion.target_key.trim();
  const hash = trimmed.lastIndexOf("#");
  const scope = hash > 0 ? trimmed.slice(0, hash) : null;
  const key = hash >= 0 && hash < trimmed.length - 1 ? trimmed.slice(hash + 1) : trimmed;
  let inferredTracker: TrackerKind | null = null;
  try {
    const host = new URL(suggestion.url).hostname.toLowerCase();
    if (host === "github.com" || host.endsWith(".github.com")) inferredTracker = "github";
    else if (host.includes("gitlab")) inferredTracker = "gitlab";
    else if (host === "linear.app" || host.endsWith(".linear.app")) inferredTracker = "linear";
    else if (host.includes("dev.azure.com") || host.includes("visualstudio.com")) inferredTracker = "azure_devops";
    else if (host.includes("codeberg.org") || host.includes("forgejo") || host.includes("gitea")) inferredTracker = "forgejo";
  } catch {
    inferredTracker = null;
  }
  return { scope, key, inferredTracker };
}
