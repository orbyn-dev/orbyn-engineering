import { useSyncExternalStore } from "react";
import { DEFAULT_SIDEBAR_WIDTH, useUi } from "../state/ui";

/** The default sidebar width in the Windows app, whose sidebar text is larger. */
export const WINDOWS_SIDEBAR_WIDTH = 252;

const onWindows = () => document.documentElement.dataset.windowFrame === "windows";

function subscribe(changed: () => void) {
  const watch = new MutationObserver(changed);
  watch.observe(document.documentElement, { attributes: true, attributeFilter: ["data-window-frame"] });
  return () => watch.disconnect();
}

/** The width the sidebar is drawn at: the person's own, or the default for this window's frame. */
export function useSidebarWidth(): number {
  const saved = useUi((state) => state.sidebarWidth);
  const custom = useUi((state) => state.sidebarWidthCustom);
  const windows = useSyncExternalStore(subscribe, onWindows);
  return windows && !custom && saved === DEFAULT_SIDEBAR_WIDTH ? WINDOWS_SIDEBAR_WIDTH : saved;
}
