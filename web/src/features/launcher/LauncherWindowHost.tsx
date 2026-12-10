import { useEffect } from "react";
import { onDataChanged } from "../../api/shell";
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

  useEffect(() => {
    void start({ configure: false });
    const refresh = () => {
      void useWorkspace.getState().refreshAll({ quick: true });
    };
    refresh();
    const stopData = onDataChanged(() => refresh());
    const onFocus = () => {
      refresh();
      void useQuickLauncher.getState().refreshState();
    };
    window.addEventListener("focus", onFocus);
    let mounted = true;
    let stopOpened: (() => void) | undefined;
    if (client) {
      const eventName = surface === "menubar" ? "menubar://opened" : "quick_launcher://opened";
      void client
        .on(eventName, () => {
          refresh();
          void useQuickLauncher.getState().refreshState();
        })
        .then((stop) => {
          if (mounted) stopOpened = stop;
          else stop();
        })
        .catch(() => undefined);
    }
    return () => {
      mounted = false;
      stopData();
      stopOpened?.();
      window.removeEventListener("focus", onFocus);
    };
  }, [start, client, surface]);

  return (
    <main className={surface === "menubar" ? "launcher-window launcher-window-menubar" : "launcher-window"}>
      {surface === "menubar" ? <MenubarPopover /> : <QuickLauncher />}
    </main>
  );
}
