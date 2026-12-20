import { parseRoute } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { useUi } from "../../../../product/state/ui";
import { inDesktopApp, openPreview, serviceSocketUrl } from "../../api";
import { VIEWPORT } from "../../browser/browserModel";

/** Only a control frame on this live thread socket can request a browser launch. */
export function terminalBrowser(threadId: string, terminalId: string | undefined, live: () => boolean) {
  const origin = serviceSocketUrl("/");
  const project = useWorkspace.getState().threads[threadId]?.project_id;
  const current = () => {
    const route = parseRoute(window.location.hash);
    const thread = useWorkspace.getState().threads[threadId];
    return live() && origin === serviceSocketUrl("/") && route.name === "thread" && route.id === threadId &&
      thread && thread.project_id === project && !thread.project_removed && !thread.lifecycle?.archived_at;
  };
  return (data: string) => {
    let frame: unknown;
    try { frame = JSON.parse(data); } catch { return false; }
    if (!frame || typeof frame !== "object" || !("type" in frame) || frame.type !== "browser.open") return false;
    if (!("threadId" in frame) || frame.threadId !== threadId ||
        !("terminalId" in frame) || frame.terminalId !== (terminalId ?? "main") ||
        !("url" in frame) || typeof frame.url !== "string" || !current()) return true;
    const url = frame.url;
    if (!/^https?:\/\/[^/]/i.test(url) || /[\s\\\p{Cc}]/u.test(url) ||
        new TextEncoder().encode(url).length > 4096 || !URL.canParse(url)) return true;
    const target = new URL(url);
    if (!target.hostname || target.username || target.password) return true;
    if (useUi.getState().linkTarget === "system") {
      const run = () => {
        if (current() && useUi.getState().linkTarget === "system") window.open(url, "_blank", "noopener,noreferrer");
      };
      // Web popups need a user gesture. A null return with noopener does not prove a popup was blocked.
      if (inDesktopApp()) run();
      else useUi.getState().pushToast(`Open ${target.host} in your browser?`, "needs", { label: "Open", run });
    } else {
      // Bind the request before the panel opens. A late response must never navigate another chat.
      void openPreview(threadId, { url, ...VIEWPORT }).then(
        (tab) => { if (current()) useUi.getState().showInBrowser({ tabId: tab.id }); },
        () => { if (current()) useUi.getState().pushToast("Couldn’t open the terminal link."); },
      );
    }
    return true;
  };
}
