import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { bridge } from "../../api/bridge";
import { isRecord } from "../../lib/storage";
import type { PointChatAction, PointChatView } from "./model";
import { pointChatChannel } from "./channel";
import { Panel } from "./Panel";
import "./pointChat.css";

export function PointChatWindow({ session }: { session: string }) {
  const [view, setView] = useState<PointChatView>();
  const [failed, setFailed] = useState(false);
  const [confirmClose, setConfirmClose] = useState(false);
  const [panelHasUnsent, setPanelHasUnsent] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const content = useRef<HTMLDivElement>(null);
  const viewHasUnsent = Boolean(
    view &&
      (view.phase === "edit" || view.phase === "expired" || view.phase === "retry") &&
      (Boolean(view.prompt?.trim()) || view.picks.length > 0),
  );
  const hasUnsentWork = panelHasUnsent || viewHasUnsent;
  const act = useCallback(async (action: PointChatAction, views?: string) => {
    try {
      await bridge()?.invoke?.("point_chat_action", { session, action, views });
    } catch {
      setFailed(true);
    }
  }, [session]);

  useEffect(() => {
    const timer = window.setTimeout(() => setFailed(true), 5000);
    const channel = pointChatChannel((payload) => {
      if (!isRecord(payload) || !Array.isArray(payload.picks) || !Array.isArray(payload.destinations)) return;
      window.clearTimeout(timer);
      setFailed(false);
      setConfirmClose(false);
      setView(payload as unknown as PointChatView);
    });
    if (channel) void act({ kind: "ready" }, channel.id);
    else setFailed(true);
    return () => { window.clearTimeout(timer); channel?.dispose(); };
  }, [act, attempt]);

  useLayoutEffect(() => {
    if (!view?.theme) return;
    const root = document.documentElement;
    root.dataset.theme = view.theme === "light" ? "light" : "dark";
    root.dataset.preset = view.theme === "dim" ? "dim" : "";
  }, [view?.theme]);

  useLayoutEffect(() => {
    const node = content.current;
    if (!node || typeof ResizeObserver === "undefined") return;
    let height = 0;
    const observer = new ResizeObserver(() => {
      const next = Math.ceil(node.getBoundingClientRect().height);
      if (next && height !== next) {
        height = next;
        act({ kind: "resize", height });
      }
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, [act]);

  useEffect(() => {
    const node = content.current;
    if (!node) return;
    if (failed && confirmClose) {
      node.querySelector<HTMLElement>("[data-connect-keep]")?.focus({ preventScroll: true });
      return;
    }
    const active = document.activeElement;
    const dropped = !active || active === document.body || active === document.documentElement || active === node
      || (node.contains(active) && active instanceof HTMLElement && "disabled" in active && Boolean((active as HTMLButtonElement).disabled));
    if (!dropped) return;
    if (failed) {
      node.querySelector<HTMLElement>("[data-connect-retry]")?.focus({ preventScroll: true });
      return;
    }
    if (view) {
      const target =
        node.querySelector<HTMLElement>("[data-initial]:not(:disabled), textarea:not(:disabled), [data-selection-retry]:not(:disabled)") ??
        node.querySelector<HTMLElement>("button:enabled");
      target?.focus({ preventScroll: true });
    }
  }, [failed, confirmClose, view]);

  return <div className="pc-window"><div ref={content}>
    {failed && <div className="pc-connect-alert" role="alert" onKeyDown={(event) => {
      if (confirmClose && event.key === "Escape" && !event.nativeEvent.isComposing && !event.repeat) {
        event.preventDefault();
        event.stopPropagation();
        setConfirmClose(false);
      }
    }}>
      {confirmClose ? <>
        <p>Discard this unsent question and selection?</p>
        <div className="pc-actions">
          <button key="discard" onClick={() => { setConfirmClose(false); void act({ kind: "discard" }); }}>Discard</button>
          <button key="keep" data-connect-keep onClick={() => setConfirmClose(false)}>Keep</button>
        </div>
      </> : <>
        <p>Couldn’t connect to Orbyn.</p>
        <div className="pc-actions">
          <button key="retry" data-connect-retry onClick={() => { setConfirmClose(false); setFailed(false); setAttempt((n) => n + 1); }}>Try again</button>
          <button key="close" onClick={() => {
            if (hasUnsentWork) setConfirmClose(true);
            else void act({ kind: "discard" });
          }}>Close</button>
        </div>
      </>}
    </div>}
    {!view && !failed && <p role="status">Connecting to Orbyn…</p>}
    {view && <Panel view={view} act={act} onUnsentChange={setPanelHasUnsent} />}
  </div></div>;
}
