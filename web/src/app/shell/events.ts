import { acceptsCommand, inCode } from "./navigation/surface";
import { dataChanged, shellChanged, threadNotice } from "../../api/shell";
import type { ShellEvent } from "../../api/types";
import { deferNavigation } from "../../product/state/navigationGuard";
import { goToHash, navigate, parseRoute } from "../../product/state/route";
// eslint-disable-next-line architecture/boundaries -- direct store subpath avoids pulling the full ide barrel into initial boot
import { useIdeMode } from "../../features/ide/ideModeStore";
import { useUi } from "../../product/state/ui";
import { runHandlers } from "../../product/shell/shortcuts";
import { runShellCommand } from "./commands";

/** Links and menu items from the desktop shell, which behave like keys pressed here. */
export function onShellEvent(event: ShellEvent) {
  switch (event.type) {
    case "navigate":
      if (inCode() && parseRoute(event.href).name !== "settings") void useIdeMode.getState().setMode("ade");
      goToHash(event.href.slice(1));
      return;
    case "command":
      if (!acceptsCommand(event.command)) return;
      if (!runHandlers(event.command)) runShellCommand(event.command, parseRoute(window.location.hash));
      return;
    case "changed":
      shellChanged();
      return;
    case "data_changed":
      dataChanged(event.what);
      return;
    case "thread_event":
      threadNotice(event.thread_id, event.seq);
      return;
    case "failed":
      useUi.getState().pushToast(event.message);
      return;
    case "show_preview": {
      if (deferNavigation(() => onShellEvent(event))) return;
      if (inCode()) void useIdeMode.getState().setMode("ade");
      navigate({ name: "thread", id: event.thread_id });
      const route = parseRoute(window.location.hash);
      if (route.name !== "thread" || route.id !== event.thread_id) return;
      // Restore this thread's tabs before opening Browser, ahead of Shell's layout effect.
      const ui = useUi.getState();
      ui.setLayoutKey(event.thread_id);
      ui.showInBrowser({ threadId: event.thread_id, tabId: event.tab_id });
      return;
    }
    case "ide_mode_changed":
    case "ide_selection_handoff":
      useIdeMode.getState().applyEvent(event);
      return;
  }
}
