import { useLayoutEffect, useRef, type RefObject } from "react";
import type { DiffSource } from "../ChangesHeader";
import type { DiffBookmark } from "../diffBookmark";

export interface UseDiffBookmarkArgs {
  bookmark?: RefObject<DiffBookmark | null>;
  root: RefObject<HTMLDivElement | null>;
  settled: boolean;
  threadId: string;
  repoId: string | undefined;
  scope: string | null;
  source: DiffSource;
  pickedRun: string | null;
  picked: string | null;
  pickedBase: string | null;
  selectedPath: string | null;
  loading: boolean;
  failed: boolean;
  wide: boolean;
  shownFully: ReadonlySet<string>;
  filter: string;
  allFiles: boolean;
  collapsed: boolean;
}

export function useDiffBookmark({
  bookmark,
  root,
  settled,
  threadId,
  repoId,
  scope,
  source,
  pickedRun,
  picked,
  pickedBase,
  selectedPath,
  loading,
  failed,
  wide,
  shownFully,
  filter,
  allFiles,
  collapsed,
}: UseDiffBookmarkArgs) {
  // The browser may still owe us a scroll event when the tab closes. Flush before
  // listener teardown, only on unmount so a file/layout update cannot save replacement DOM.
  const flushPosition = useRef<(() => void) | null>(null);
  useLayoutEffect(() => () => { flushPosition.current?.(); }, []);
  useLayoutEffect(() => {
    if (!bookmark || !settled || loading || failed) return;
    const patch = root.current?.querySelector<HTMLElement>(".x2main");
    const list = root.current?.querySelector<HTMLElement>(".fl2");
    if (!patch || !list) return;
    const previous = bookmark.current;
    if (previous?.threadId === threadId && previous.repoId === repoId && previous.scope === scope && previous.path === selectedPath) {
      patch.scrollTop = previous.top;
      list.scrollTop = previous.listTop;
    } else {
      patch.scrollTop = 0;
    }
    // Scroll events only update the bookmark, never React state. A layout switch replaces both nodes.
    const remember = () => {
      bookmark.current = {
        threadId, repoId, source, pickedRun, picked, pickedBase, path: selectedPath, scope, filter, allFiles, collapsed,
        top: patch.scrollTop, listTop: list.scrollTop, full: selectedPath !== null && shownFully.has(selectedPath),
      };
    };
    remember();
    flushPosition.current = remember;
    patch.addEventListener("scroll", remember);
    list.addEventListener("scroll", remember);
    return () => {
      flushPosition.current = null;
      patch.removeEventListener("scroll", remember);
      list.removeEventListener("scroll", remember);
    };
  }, [bookmark, root, settled, threadId, repoId, scope, source, pickedRun, picked, pickedBase, selectedPath, loading, failed, wide, shownFully, filter, allFiles, collapsed]);
}
