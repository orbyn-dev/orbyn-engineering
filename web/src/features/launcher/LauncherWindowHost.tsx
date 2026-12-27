import { useEffect, useRef } from "react";
import { onDataChanged } from "../../api/shell";
import { COALESCE_MS } from "../../lib/dataRefresh";
import { useWorkspace } from "../../product/state/workspace";
import { MenubarPopover } from "./MenubarPopover";
import { QuickLauncher } from "./QuickLauncher";
import { useQuickLauncher } from "./runtime";
import "./launcher.css";

export type LauncherSurface = "menubar" | "quick-launcher";

export function launcherWindowRoute(hash: string): LauncherSurface | null {
  if (hash === "#/menubar") return "menubar";
  if (hash === "#/quick-launcher") return "quick-launcher";
  return null;
}

/**
 * Hosts the standalone `#/menubar` or `#/quick-launcher` desktop shell window, keeping workspace
 * threads, projects, approvals, and shell shortcut state fresh while open.
 */
export function LauncherWindowHost({ surface }: { surface: LauncherSurface }) {
  const start = useQuickLauncher((state) => state.start);
  const client = useQuickLauncher((state) => state.client);

  const wake = useRef<() => void>(() => {});

  useEffect(() => {
    void start({ configure: false });
    let hidden = document.visibilityState === "hidden";
    const refresh = () => {
      void useWorkspace.getState().refreshAll({ quick: true });
    };
    // The desktop hides both overlays on blur. A WebView may not signal a
    // visibility change, so focus and the native opened event also resume work.
    const hide = () => { hidden = true; };
    let lastWake = performance.now();
    const reveal = () => {
      const now = performance.now();
      if (!hidden && now - lastWake < COALESCE_MS) return;
      hidden = false;
      lastWake = now;
      refresh();
      void useQuickLauncher.getState().refreshState();
    };
    const visibility = () => document.visibilityState === "hidden" ? hide() : reveal();
    wake.current = reveal;
    if (!hidden) refresh();
    const stopData = onDataChanged(() => {
      if (!hidden) refresh();
    });
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("blur", hide);
    window.addEventListener("focus", reveal);
    return () => {
      stopData();
      document.removeEventListener("visibilitychange", visibility);
      window.removeEventListener("blur", hide);
      window.removeEventListener("focus", reveal);
    };
  }, [start]);

  useEffect(() => {
    let mounted = true;
    let stopOpened: (() => void) | undefined;
    if (client) {
      const eventName = surface === "menubar" ? "menubar://opened" : "quick_launcher://opened";
      void client
        .on(eventName, () => {
          if (mounted) wake.current();
        })
        .then((stop) => {
          if (mounted) stopOpened = stop;
          else stop();
        })
        .catch(() => undefined);
    }
    return () => {
      mounted = false;
      stopOpened?.();
    };
  }, [client, surface]);

  return (
    <main className={surface === "menubar" ? "launcher-window launcher-window-menubar" : "launcher-window"}>
      {surface === "menubar" ? <MenubarPopover /> : <QuickLauncher />}
    </main>
  );
}
