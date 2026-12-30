import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useRef, type ReactNode, type RefObject } from "react";
import type { PullFile } from "../../../api/types";
import { useAsync, type AsyncOptions, type LoadContext } from "../../../lib/useAsync";
import { viewportBounds } from "../../../ui/usePopover";
import { pullsApi, pullsIn } from "../api";

/**
 * Which repository of the project the open pull request is in: a number belongs to one repository, so a
 * project with several can have a #7 in each. Absent is the project's own repository, which sends nothing,
 * so a project with one is unchanged. The detail page's parts read it here instead of each taking a prop.
 */
const PullRepo = createContext<string | undefined>(undefined);

export function PullRepoScope({ repoId, children }: { repoId?: string; children: ReactNode }) {
  return <PullRepo.Provider value={repoId}>{children}</PullRepo.Provider>;
}

export const usePullRepo = () => useContext(PullRepo);

/** The part of a read's cache key that tells one repository's pull request from another's of the same number. */
export const repoPart = (repoId?: string) => (repoId ? `@${repoId}` : "");

/** The service cache is keyed by pull number. Read the forge for a new head or an explicit retry,
 * but retain the service's write-through copy immediately after a viewed mark. */
export function useFileReader(projectId: string, number: number, head?: string, expectedHead?: string) {
  const repoId = usePullRepo();
  const identity = head || expectedHead ? JSON.stringify([projectId, repoId, number, head, expectedHead]) : null;
  const loaded = useRef<string | null>(null);
  return async (signal: AbortSignal, how: LoadContext) => {
    const api = pullsIn(repoId);
    const force = how.force || loaded.current !== identity;
    const files = expectedHead
      ? await api.files(projectId, number, signal, undefined, force, expectedHead)
      : force
      ? await api.files(projectId, number, signal, undefined, true)
      : await api.files(projectId, number, signal);
    if (!signal.aborted) loaded.current = identity;
    return files;
  };
}

/** Never render the previous revision during the render before useAsync resets its key. */
export function useFileList(key: string, load: (signal: AbortSignal, how: LoadContext) => Promise<PullFile[]>, options: AsyncOptions) {
  const result = useAsync(key, async (signal, how) => ({ key, rows: await load(signal, how) }), options);
  const { reload, reloadNow, refreshing } = result;
  if (result.status === "error") return { status: "error" as const, data: null, error: result.error, refreshing, reload, reloadNow };
  if (result.data?.key !== key) return { status: "loading" as const, data: null, error: null, refreshing: true, reload, reloadNow };
  return { status: "ready" as const, data: result.data.rows, error: null, refreshing, reload, reloadNow };
}

const RETRY_SCROLL_CLEARANCE = 12;

const parsePositivePx = (value: string): number => {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
};

function targetScrollClearance(target: HTMLElement): { start: number; end: number } {
  const style = getComputedStyle(target);
  const outlineWidth = style.outlineStyle === "none" ? 0 : parsePositivePx(style.outlineWidth);
  const outlinePad = outlineWidth > 0 ? outlineWidth + parsePositivePx(style.outlineOffset) : 0;
  return {
    start: Math.max(RETRY_SCROLL_CLEARANCE, parsePositivePx(style.scrollMarginBlockStart || style.scrollMarginTop), outlinePad),
    end: Math.max(RETRY_SCROLL_CLEARANCE, parsePositivePx(style.scrollMarginBlockEnd || style.scrollMarginBottom), outlinePad),
  };
}

function isVerticalScroller(el: HTMLElement): boolean {
  if (el === document.scrollingElement || el === document.documentElement || el.scrollHeight <= el.clientHeight) return false;
  const overflowY = getComputedStyle(el).overflowY;
  return overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay";
}

function computeRevealDelta(top: number, bottom: number, visTop: number, visBottom: number, clearance: { start: number; end: number }): number {
  const needTop = top - clearance.start;
  const needBottom = bottom + clearance.end;
  if (needTop < visTop) return needTop - visTop;
  if (needBottom > visBottom) return Math.min(needBottom - visBottom, Math.max(0, needTop - visTop));
  return 0;
}

function scrollToReveal(scroller: HTMLElement, target: HTMLElement, rectBefore: DOMRect, delta: number, virtualShift: number): number {
  const before = scroller.scrollTop;
  const next = Math.min(Math.max(0, scroller.scrollHeight - scroller.clientHeight), Math.max(0, before + delta));
  if (next === before) return virtualShift;
  scroller.scrollTop = next;
  const applied = scroller.scrollTop - before;
  if (applied === 0) return virtualShift;
  const rectAfter = target.getBoundingClientRect();
  return rectAfter.top === rectBefore.top && rectAfter.bottom === rectBefore.bottom ? virtualShift + applied : virtualShift;
}

/** Reveals a restored focus target inside scrollable ancestors and zoomed viewports without scrolling if already visible. */
function revealFocusTarget(target: Element | null) {
  if (!(target instanceof HTMLElement) || target === document.body || target === document.documentElement || !target.isConnected) return;
  const initialRect = target.getBoundingClientRect();
  if (initialRect.width === 0 && initialRect.height === 0) return;
  const { scale, height: viewportHeight } = viewportBounds();
  if (viewportHeight <= 0) return;
  const clearance = targetScrollClearance(target);
  let virtualShift = 0;

  for (let node = target.parentElement; node; node = node.parentElement) {
    if (!isVerticalScroller(node)) continue;
    const rect = target.getBoundingClientRect();
    const box = node.getBoundingClientRect();
    const hasBox = box.width > 0 || box.height > 0;
    const visTop = hasBox ? Math.max(box.top / scale, 0) : 0;
    const visBottom = hasBox ? Math.min(box.bottom / scale, viewportHeight) : viewportHeight;
    if (visBottom <= visTop) continue;
    const delta = computeRevealDelta(rect.top / scale - virtualShift, rect.bottom / scale - virtualShift, visTop, visBottom, clearance);
    if (delta !== 0) virtualShift = scrollToReveal(node, target, rect, delta, virtualShift);
  }

  const finalRect = target.getBoundingClientRect();
  const remaining = computeRevealDelta(finalRect.top / scale - virtualShift, finalRect.bottom / scale - virtualShift, 0, viewportHeight, clearance);
  if (remaining === 0) return;

  const rootScroller = document.scrollingElement instanceof HTMLElement ? document.scrollingElement : null;
  if (rootScroller && rootScroller.scrollHeight > rootScroller.clientHeight) {
    virtualShift = scrollToReveal(rootScroller, target, finalRect, remaining, virtualShift);
  }
  const postRect = target.getBoundingClientRect();
  const stillClipped = computeRevealDelta(postRect.top / scale - virtualShift, postRect.bottom / scale - virtualShift, 0, viewportHeight, clearance);
  if (Math.abs(stillClipped) > 0.5) target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

/**
 * Preserves keyboard/pointer retry focus across PullCode file loads: keeps focus on Retry across
 * repeated errors, returns focus to Revision on recovery, ignores OS window blur/refocus, and never
 * steals focus if the user deliberately moved elsewhere while loading.
 */
export function useFilesRetryFocus({
  files,
  revision,
  rootRef,
  revisionRef,
  retryRef,
  onStale,
}: {
  files: ReturnType<typeof useAsync<PullFile[]>> | ReturnType<typeof useFileList>;
  revision: string;
  rootRef: RefObject<HTMLDivElement | null>;
  revisionRef: RefObject<HTMLButtonElement | null>;
  retryRef: RefObject<HTMLButtonElement | null>;
  onStale?: () => void;
}) {
  const { status, refreshing, error } = files;
  const pendingRef = useRef(false);
  const seenPendingRef = useRef(false);
  const movedAwayRef = useRef(false);
  const watchCleanupRef = useRef<(() => void) | null>(null);
  const prevRef = useRef({ status, refreshing, error, revision });

  const stopWatch = useCallback(() => { watchCleanupRef.current?.(); }, []);
  const startWatch = useCallback(() => {
    watchCleanupRef.current?.();
    const isRetryOrLost = (target: EventTarget | null, allowContainer: boolean) => {
      if (!(target instanceof Node)) return allowContainer;
      if (allowContainer && (target === document || target === document.documentElement || target === document.body || target === rootRef.current)) return true;
      const retry = retryRef.current;
      return Boolean(retry && (target === retry || retry.contains(target)));
    };
    const onFocusIn = (event: FocusEvent) => { if (pendingRef.current && !isRetryOrLost(event.target, true)) movedAwayRef.current = true; };
    const onPointerDown = (event: PointerEvent) => { if (pendingRef.current && !isRetryOrLost(event.target, false)) movedAwayRef.current = true; };
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    watchCleanupRef.current = () => {
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
      watchCleanupRef.current = null;
    };
  }, [rootRef, retryRef]);

  useEffect(() => () => stopWatch(), [stopWatch]);

  useLayoutEffect(() => {
    const prev = prevRef.current;
    prevRef.current = { status, refreshing, error, revision };
    if (prev.revision !== revision) {
      pendingRef.current = seenPendingRef.current = movedAwayRef.current = false;
      stopWatch();
      return;
    }
    if (!pendingRef.current) return;
    if (status === "loading" || refreshing) {
      seenPendingRef.current = true;
      return;
    }
    const settled = seenPendingRef.current || prev.status === "loading" || prev.refreshing || (status === "error" && error !== prev.error) || (status === "ready" && prev.status === "error");
    if (!settled) return;

    pendingRef.current = seenPendingRef.current = false;
    const moved = movedAwayRef.current;
    movedAwayRef.current = false;
    stopWatch();
    if (moved) return;

    const active = document.activeElement;
    const retry = retryRef.current;
    const lostOrRetry = !active || active === document.body || active === document.documentElement || !active.isConnected || Boolean(retry && (active === retry || retry.contains(active)));
    if (!lostOrRetry) return;

    if (status === "ready") {
      const target = revisionRef.current ?? rootRef.current?.querySelector<HTMLElement>('input:not(:disabled), button:not(:disabled), [tabindex]:not([tabindex="-1"])') ?? null;
      if (target?.isConnected && !(target as HTMLButtonElement).disabled && !target.closest("[hidden], [inert]")) {
        target.focus({ preventScroll: true });
        revealFocusTarget(target);
      }
    } else if (status === "error" && retry?.isConnected && !retry.disabled && !retry.closest("[hidden], [inert]")) {
      if (active !== retry) retry.focus({ preventScroll: true });
      revealFocusTarget(retry);
    }
  }, [status, refreshing, error, revision, rootRef, revisionRef, retryRef, stopWatch]);

  return () => {
    if (files.status !== "error") return;
    const retry = retryRef.current;
    const active = document.activeElement;
    const inError = Boolean(retry && (active === retry || retry.contains(active) || retry.closest(".error-state")?.contains(active)));
    const track = !active || active === document.body || active === document.documentElement || inError;
    pendingRef.current = track;
    seenPendingRef.current = track && (status === "loading" || refreshing);
    movedAwayRef.current = false;
    if (track) startWatch();
    else stopWatch();
    if (files.error.code === "pull_head_changed" && onStale) onStale();
    else void files.reloadNow();
  };
}

/** Resolves the repository name when a project has several repositories or `repoId` is scoped (`pull-detail-repo`). */
export function usePullRepoName(projectId: string, repoId: string | undefined, enabled: boolean): string | null {
  const read = useAsync(`pull-project-repos:${projectId}:${enabled}`, (signal) =>
    enabled ? pullsApi.projectRepos(projectId, signal) : Promise.resolve([]),
  );
  const repos = read.data ?? [];
  if (repos.length <= 1 && repoId === undefined) return null;
  return repos.find((entry) => (repoId ? entry.id === repoId : entry.primary))?.name ?? null;
}

/** Appends the repository-only merge/review sentence (`pull-detail-repo`) when inside a multi-repository project. */
export function withRepoMergeHint(
  gate: { enabled: boolean; hint: string; tip?: string },
  repoName: string | null,
  hasLinkedThreads = false,
): { enabled: boolean; hint: string; tip?: string } {
  if (!repoName) return gate;
  const note = hasLinkedThreads
    ? `Merge and Review act on ${repoName} only; the other repositories\u2019 pull requests in this thread are not touched.`
    : `Merge and Review act on ${repoName} only.`;
  const base = gate.hint.trim();
  const prefix = base ? (/[.!?…]$/.test(base) ? base : `${base}.`) : "";
  return { ...gate, hint: prefix ? `${prefix} ${note}` : note };
}
