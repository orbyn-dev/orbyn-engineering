import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { slugify } from "../../../lib/format";
import { ACCESS } from "../../../product/composer/access";
import { useWorkspace } from "../../../product/state/workspace";
import { useUi } from "../../../product/state/ui";
import { isSnapShotSource, withoutAccessibleText } from "../../snapshot";
import { useListRemovalFocus } from "../../thread";
import { DRAFT_KEY, useDraftStore, worktreePurpose } from "../../../product/state/draftStore";
import type { CreateThread, PermissionMode, Thread } from "../../../api/types";
import type { MenuItem } from "../../../ui/Menu";
import { queryPreferences } from "../api";

export function removeSnapshotText(key?: string) {
  const { snapShots, setSnapShots } = useDraftStore.getState();
  if (snapShots.length) setSnapShots(snapShots.map((shot) =>
    (key === undefined || shot.key === key) && isSnapShotSource(shot.source) && shot.source.accessible_text !== undefined
      ? { ...shot, source: withoutAccessibleText(shot.source) } : shot));
}

// A new-thread draft may be parked while another conversation is open.
useUi.subscribe((state, previous) => {
  if (previous.snapshotIncludeAccessibility && !state.snapshotIncludeAccessibility) removeSnapshotText();
});

export type OpenMenu = { kind: "checkout"; x: number; y: number; trigger?: HTMLElement };

export interface ModelChoice {
  engine: string;
  model: string | null;
}

export const MAX_PREVIOUS_WORKTREES = 5;

export const useThreadList = () => {
  const threads = useWorkspace((state) => state.threads);
  return useMemo(() => Object.values(threads), [threads]);
};

/** The checkout purposes the composer offers, newest first. */
export const recentWorktreePurposes = (threads: Thread[], projectId: string | null) =>
  [...new Set(
    threads
      .filter((thread) => thread.project_id === projectId && thread.worktree)
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at))
      .map((thread) => worktreePurpose(thread.worktree?.path ?? "")),
  )].slice(0, MAX_PREVIOUS_WORKTREES);

/** A worktree purpose nothing else has, so each background send gets its own checkout. */
export const uniquePurpose = (base: string) => [slugify(base) || "thread", crypto.randomUUID().slice(0, 6)].join("-");

/**
 * The seed a draft hands the service for the new worktree's branch name: the typed goal
 * with its whitespace normalized, cut to 50 characters plus `...` when longer, so 53
 * characters at most. It names the branch only and never becomes the thread title, which
 * stays "New thread" so the first message still generates it.
 */
export const branchNameSeed = (text: string): string => {
  const normalized = text.trim().replace(/\s+/gu, " ");
  const characters = Array.from(normalized);
  return characters.length <= 50 ? normalized : `${characters.slice(0, 50).join("")}...`;
};

/** Resolves the worktree purpose sent to `createThread` for foreground, background, or voice draft launches. */
export function resolveDraftWorktreePurpose(
  worktree: string | null,
  reused: string | null,
  seed: string,
  unique = false,
): string | null {
  if (worktree === null) return null;
  if (worktree === reused) return worktree;
  return unique ? uniquePurpose(worktree) : slugify(worktree) || uniquePurpose(seed);
}

/** Builds a `createThread` payload with Chief-of-Staff default sentinels and worktree branch metadata. */
export function buildDraftCreateThreadPayload(params: {
  projectId: string | null;
  engine: string;
  model: string | null;
  effort: string | null;
  options: Record<string, string>;
  modelDefaultsOverridden: boolean;
  chief: { engine: string; model?: string | null; effort?: string | null } | null;
  title: string | null;
  purpose: string | null;
  reused: string | null;
  branchSeed: string;
  baseBranch: string;
}): CreateThread {
  const newWorktree = params.purpose !== null && params.purpose !== params.reused;
  const sameChiefEngine = params.engine === params.chief?.engine;
  return {
    ...(params.projectId ? { project_id: params.projectId } : {}),
    engine: params.engine,
    model: params.model ?? (params.modelDefaultsOverridden && params.chief?.model && sameChiefEngine ? "default" : null),
    ...(params.effort !== null
      ? { effort: params.effort }
      : params.modelDefaultsOverridden && params.chief?.effort && sameChiefEngine
        ? { effort: "" }
        : {}),
    ...(Object.keys(params.options).length ? { options: params.options } : {}),
    title: params.title,
    worktree: params.purpose,
    ...(newWorktree ? { branch_name_seed: branchNameSeed(params.branchSeed) } : {}),
    ...(newWorktree && params.baseBranch.trim() ? { base_branch: params.baseBranch.trim() } : {}),
    skill_profile: null,
  };
}

/** Inserts text into a draft string at a clamped selection range. */
export function spliceTextAt(current: string, inserted: string, selectionStart: number, selectionEnd: number): string {
  const start = Math.max(0, Math.min(selectionStart, current.length));
  const end = Math.max(start, Math.min(selectionEnd, current.length));
  return `${current.slice(0, start)}${inserted}${current.slice(end)}`;
}

/** Inserts a dictated transcript at the textarea selection with boundary spacing. */
export function insertTranscriptAt(current: string, transcript: string, selectionStart: number, selectionEnd: number): { next: string; caret: number } | null {
  const trimmed = transcript.trim();
  if (!trimmed) return null;
  const start = Math.max(0, Math.min(selectionStart, current.length));
  const end = Math.max(start, Math.min(selectionEnd, current.length));
  const before = current.slice(0, start), after = current.slice(end);
  const lead = before.length > 0 && !/\s$/u.test(before) ? " " : "";
  const trail = after.length > 0 && !/^\s/u.test(after) ? " " : "";
  return { next: `${before}${lead}${trimmed}${trail}${after}`, caret: start + lead.length + trimmed.length };
}

/** Stable React keys for draft file attachments with a deterministic collision counter. */
export function keyedFiles(files: readonly File[]): { file: File; key: string }[] {
  const seen = new Map<string, number>();
  return files.map((file) => {
    const base = `${file.name}:${file.size}:${file.lastModified}`, count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    return { file, key: count === 0 ? base : `${base}#${count}` };
  });
}

/** Loads the configured default permission mode without flashing or submitting full_access prematurely. */
export function useDefaultAccessMode(preferencesRevision: number) {
  const [chosenAccess, setAccess] = useState<PermissionMode | null>(null);
  const [accessReady, setAccessReady] = useState(false);
  const editedRef = useRef(false);
  useEffect(() => {
    if (editedRef.current) return;
    const abort = new AbortController();
    setAccessReady(false);
    queryPreferences({ scope: {}, keys: ["default_permission_mode"] }, abort.signal).then(
      (res) => {
        if (abort.signal.aborted) return;
        const val = res.rows?.find((e) => e.key === "default_permission_mode")?.value;
        if (!editedRef.current) setAccess(typeof val === "string" && val in ACCESS ? (val as PermissionMode) : "supervised");
        setAccessReady(true);
      },
      () => { if (!abort.signal.aborted) { if (!editedRef.current) setAccess((p) => p ?? "supervised"); setAccessReady(true); } },
    );
    return () => abort.abort();
  }, [preferencesRevision]);
  const pickAccess = useCallback((mode: PermissionMode) => { editedRef.current = true; setAccess(mode); setAccessReady(true); }, []);
  return { chosenAccess: chosenAccess ?? "supervised", accessReady, pickAccess };
}

/** Builds the checkout picker menu items for DraftView. */
export function checkoutMenuItems({
  worktree,
  reused,
  earlier,
  setWorktree,
  setReused,
}: {
  worktree: string | null;
  reused: string | null;
  earlier: readonly string[];
  setWorktree(value: string | null): void;
  setReused(value: string | null): void;
}): MenuItem[] {
  const activeReused = reused || null;
  const otherEarlier = activeReused ? earlier.filter((purpose) => purpose !== activeReused) : earlier;
  return [
    {
      label: "Current checkout",
      selected: worktree === null,
      onSelect: () => { setWorktree(null); setReused(null); },
    },
    ...(activeReused ? [{
      label: `This worktree: ${activeReused}`,
      selected: worktree === activeReused,
      onSelect: () => setWorktree(activeReused),
    }] : []),
    {
      label: "New worktree",
      selected: worktree !== null && worktree !== activeReused,
      onSelect: () => setWorktree(""),
    },
    ...otherEarlier.map((purpose, at) => ({
      label: purpose,
      separatorBefore: at === 0,
      selected: false,
      onSelect: () => { setWorktree(purpose); setReused(purpose); },
    })),
  ];
}

/** Returns focus to `target` once `active` clears after a user action, without stealing external focus. */
export function useReturnFocusOnClear(active: boolean, target: RefObject<HTMLElement | null>) {
  const pending = useRef(false);
  useEffect(() => {
    if (active || !pending.current) return;
    pending.current = false;
    const held = document.activeElement;
    if (held === null || held === document.body || held === document.documentElement) {
      target.current?.focus({ preventScroll: true });
    }
  }, [active, target]);
  return () => { pending.current = true; };
}

/** Restores focus to a neighboring Point and Chat chip or the Message textarea when a draft chip removes itself. */
export function useDraftSnapshotFocus(snapShots: readonly { key: string }[], field: RefObject<HTMLTextAreaElement | null>) {
  const keys = useMemo(() => snapShots.map((shot) => shot.key), [snapShots]);
  return useListRemovalFocus(keys, DRAFT_KEY, () => field.current);
}
