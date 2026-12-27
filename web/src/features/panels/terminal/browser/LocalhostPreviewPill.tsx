import { Globe } from "lucide-react";
import { useEffect, useRef, useState, type MouseEvent } from "react";
import { parseRoute } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { useUi } from "../../../../product/state/ui";
import { openPreview, serviceSocketUrl } from "../../api";
import { VIEWPORT } from "../../browser/browserModel";
import { loopbackLabel } from "./localhostDetector";

export interface LocalhostPreviewPillProps {
  threadId?: string;
  urls: readonly string[];
  className?: string;
  onOpen?(url: string): void;
}

/** Compact one-click pill that opens a detected terminal localhost server in the browser preview. */
export function LocalhostPreviewPill({ threadId, urls, className, onOpen }: LocalhostPreviewPillProps) {
  const [opening, setOpening] = useState(false);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const url = urls.length > 0 ? urls[urls.length - 1] : null;
  if (!url) return null;

  const host = loopbackLabel(url);

  const handleOpen = (event: MouseEvent<HTMLButtonElement>) => {
    event.stopPropagation();
    if (opening) return;

    if (onOpen) {
      onOpen(url);
      return;
    }

    const { linkTarget, showInBrowser, pushToast } = useUi.getState();
    if (linkTarget === "system" || !threadId) {
      window.open(url, "_blank", "noopener,noreferrer");
      return;
    }

    const origin = serviceSocketUrl("/");
    const project = useWorkspace.getState().threads[threadId]?.project_id;
    const isStillCurrent = () => {
      if (!mountedRef.current || origin !== serviceSocketUrl("/")) return false;
      const route = parseRoute(window.location.hash);
      const thread = useWorkspace.getState().threads[threadId];
      return route.name === "thread" && route.id === threadId &&
        Boolean(thread) && thread?.project_id === project && !thread?.project_removed && !thread?.lifecycle?.archived_at;
    };

    setOpening(true);
    void openPreview(threadId, { url, ...VIEWPORT }).then(
      (tab) => {
        if (mountedRef.current) setOpening(false);
        if (isStillCurrent()) showInBrowser({ tabId: tab.id });
      },
      () => {
        if (mountedRef.current) setOpening(false);
        if (isStillCurrent()) pushToast("Couldn’t open the terminal link.");
      },
    );
  };

  return (
    <button
      type="button"
      className={className ? `term-localhost-pill ${className}` : "term-localhost-pill"}
      aria-label={`Open in browser: ${host}`}
      title={url}
      disabled={opening}
      onClick={handleOpen}
    >
      <Globe size={12} aria-hidden />
      <span>Open in browser</span>
      <span className="term-localhost-host">{host}</span>
    </button>
  );
}
