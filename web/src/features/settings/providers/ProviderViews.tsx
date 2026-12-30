import { ChevronLeft } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type FocusEvent as ReactFocusEvent } from "react";
import { api, importHistorySession, scanHistory } from "../api";
import type { HistoryScan } from "../../../generated/HistoryScan";
import type { HistorySession } from "../../../generated/HistorySession";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton } from "../../../ui/native";
import { Empty, Loading } from "../../../product/ui/states";
import { folderName, historyKey, SessionPickTable } from "../../../product/ui/SessionPickTable";

export function formatRegistryClock(at: number): string {
  return new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
}

export function staleRegistryAlert(scope: string, errorMessage: string | undefined, at: number | null): string {
  const src = at !== null ? `from ${formatRegistryClock(at)}` : "from the last successful load";
  return `${scope} ${errorMessage ? `${errorMessage} ` : ""}Showing the previous result ${src}.`;
}

export function staleRegistryCaption(at: number | null, empty = false): string {
  const src = at !== null ? `from ${formatRegistryClock(at)}` : "from the last successful load";
  return `Stale · showing ${empty ? "the previous empty result" : "previous results"} ${src} because the last refresh failed.`;
}

const isFocusLost = (el: Element | null) => !el || el === document.body || el === document.documentElement || !el.isConnected;
const canFocus = (el: HTMLElement | null): el is HTMLElement =>
  Boolean(el && el.isConnected && !(el as HTMLButtonElement).disabled && !el.closest("[hidden], [inert]"));

function focusControl(el: HTMLElement): void {
  el.focus({ preventScroll: true });
  if (document.activeElement === el) el.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

/** Preserves focus across registry Refresh/Recheck and Retry cycles without stealing deliberate moves. */
export function useRegistryRetryFocus({ isError, busy, error, onRetry, onRefresh }: {
  isError: boolean; busy: boolean; error: unknown; onRetry: () => void; onRefresh: () => void;
}) {
  const recoverRef = useRef<HTMLButtonElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const pendingRef = useRef<"refresh" | "retry" | null>(null);
  const movedRef = useRef(false);
  const retryOwnedRef = useRef(false);
  const blurSeqRef = useRef(0);
  const blurPendingRef = useRef<HTMLButtonElement | null>(null);
  const windowBlurredRef = useRef(false);
  const prevRef = useRef({ isError, busy, error, retrySeq: 0 });
  const [retrySeq, setRetrySeq] = useState(0);
  const callbacksRef = useRef({ onRetry, onRefresh });
  useLayoutEffect(() => { callbacksRef.current = { onRetry, onRefresh }; });

  useLayoutEffect(() => {
    windowBlurredRef.current = false;
    const onWinBlur = () => { windowBlurredRef.current = true; };
    const onWinFocus = () => { windowBlurredRef.current = false; };
    const onFocusIn = (event: FocusEvent) => {
      windowBlurredRef.current = false;
      const target = event.target;
      if (!(target instanceof Element) || isFocusLost(target)) return;
      if (target === retryRef.current) {
        blurSeqRef.current += 1; blurPendingRef.current = null; retryOwnedRef.current = true;
        if (pendingRef.current === "refresh") movedRef.current = true;
        return;
      }
      retryOwnedRef.current = false;
      if (target === recoverRef.current) {
        if (pendingRef.current === "retry") movedRef.current = true;
        else if (pendingRef.current === "refresh") movedRef.current = false;
      } else if (pendingRef.current) movedRef.current = true;
    };
    const onPointerDown = (event: PointerEvent) => {
      if (event.button !== 0 || event.pointerType === "touch") return;
      const target = event.target as Node | null;
      if (target && (retryRef.current?.contains(target) || recoverRef.current?.contains(target))) return;
      if (document.activeElement !== retryRef.current) {
        retryOwnedRef.current = false;
        if (pendingRef.current === "retry") movedRef.current = true;
      }
      if (document.activeElement !== recoverRef.current && pendingRef.current === "refresh") movedRef.current = true;
    };
    window.addEventListener("blur", onWinBlur);
    window.addEventListener("focus", onWinFocus);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      blurSeqRef.current += 1;
      window.removeEventListener("blur", onWinBlur);
      window.removeEventListener("focus", onWinFocus);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, []);

  useLayoutEffect(() => {
    const prev = prevRef.current;
    const pendingBlur = blurPendingRef.current;
    if (prev.isError && !isError && pendingBlur?.isConnected && !pendingBlur.disabled
      && !windowBlurredRef.current && document.activeElement !== pendingBlur) {
      retryOwnedRef.current = false; blurPendingRef.current = null;
    }
    prevRef.current = { isError, busy, error, retrySeq };
    if (isError && busy) return;
    const lost = isFocusLost(document.activeElement);
    const reset = () => { pendingRef.current = null; movedRef.current = false; };
    if (prev.isError && !isError) {
      const restore = (!movedRef.current && pendingRef.current !== null) || retryOwnedRef.current;
      retryOwnedRef.current = false; blurPendingRef.current = null;
      if (busy && restore) {
        pendingRef.current = "refresh";
        movedRef.current = false;
      } else {
        reset();
        if (restore && lost && canFocus(recoverRef.current)) focusControl(recoverRef.current);
      }
    } else if (isError && pendingRef.current === "retry" && ((prev.busy && !busy) || error !== prev.error || retrySeq !== prev.retrySeq)) {
      const moved = movedRef.current; reset();
      if (!moved && lost && canFocus(retryRef.current)) focusControl(retryRef.current);
    } else if (!busy && prev.busy && pendingRef.current === "refresh") {
      const moved = movedRef.current; reset();
      if (!moved && lost && canFocus(recoverRef.current)) focusControl(recoverRef.current);
    }
  }, [isError, busy, error, retrySeq]);

  const start = useCallback((kind: "refresh" | "retry", el: HTMLButtonElement | null, run: () => void) => {
    if (busy) return;
    const active = document.activeElement;
    pendingRef.current = (el !== null && active === el) || isFocusLost(active) ? kind : null;
    movedRef.current = false;
    if (kind === "retry") setRetrySeq((seq) => seq + 1);
    run();
  }, [busy]);
  const onRefreshClick = useCallback(() => start("refresh", recoverRef.current, callbacksRef.current.onRefresh), [start]);
  const onRetryClick = useCallback(() => start("retry", retryRef.current, callbacksRef.current.onRetry), [start]);
  const onRetryFocus = useCallback(() => {
    windowBlurredRef.current = false; blurSeqRef.current += 1; blurPendingRef.current = null; retryOwnedRef.current = true;
  }, []);
  const onRetryBlur = useCallback((event: ReactFocusEvent<HTMLButtonElement>) => {
    const target = event.currentTarget, related = event.relatedTarget;
    if (related instanceof Node && related !== target) {
      blurSeqRef.current += 1; blurPendingRef.current = null; retryOwnedRef.current = false;
      if (pendingRef.current === "retry") movedRef.current = true;
      return;
    }
    if (related !== null || !target.isConnected || target.disabled || windowBlurredRef.current || document.activeElement === target) return;
    const token = ++blurSeqRef.current;
    blurPendingRef.current = target;
    queueMicrotask(() => {
      if (blurSeqRef.current !== token) return;
      if (blurPendingRef.current === target) blurPendingRef.current = null;
      if (!windowBlurredRef.current && target.isConnected && !target.disabled && document.activeElement !== target) {
        retryOwnedRef.current = false;
        if (pendingRef.current === "retry") movedRef.current = true;
      }
    });
  }, []);

  return {
    refreshProps: { ref: recoverRef, onClick: onRefreshClick },
    retryProps: { ref: retryRef, onClick: onRetryClick, onFocus: onRetryFocus, onBlur: onRetryBlur },
  };
}


export function BackBar({
  title,
  onBack,
  backLabel = "Providers",
  children,
}: {
  title: string;
  onBack(): void;
  backLabel?: string;
  children?: React.ReactNode;
}) {
  return (
    <div className="set-back">
      <NativeButton size="sm" variant="ghost" icon={<ChevronLeft size={13} strokeWidth={1.5} aria-hidden />} onClick={onBack}>{backLabel}</NativeButton>
      <h2 className="set-back-title" tabIndex={-1}>{title}</h2>
      {children ? <span className="set-back-end">{children}</span> : null}
    </div>
  );
}

/** Sessions the coding agents kept outside Orbyn, picked and imported as threads. */
export function HistoryImportView({ onBack }: { onBack(): void }) {
  const pushToast = useUi((state) => state.pushToast);
  const [scan, setScan] = useState<HistoryScan | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState<string | null>(null);
  const find = async () => {
    setBusy("scan");
    try {
      const next = await scanHistory();
      setScan(next);
      setPicked(new Set(next.sessions.filter((session) => session.importable && !session.thread_id).map(historyKey)));
    } catch (failure) {
      pushToast(`Couldn't read agent history: ${toFailure(failure).message}`);
    } finally { setBusy(null); }
  };
  const scanned = useRef(false);
  useEffect(() => {
    if (scanned.current) return;
    scanned.current = true;
    void find();
  });
  const available = (scan?.sessions ?? []).filter((session) => session.importable && !session.thread_id);
  const importPicked = async () => {
    setBusy("import");
    let last: string | null = null, done = 0;
    for (const session of available.filter((entry) => picked.has(historyKey(entry)))) {
      try {
        const result = await importHistorySession(session.engine, session.session_id);
        last = result.thread_id; done += 1;
      } catch (failure) { pushToast(`Couldn't import ${session.title}: ${toFailure(failure).message}`); }
    }
    await useWorkspace.getState().refreshAll();
    setBusy(null);
    if (done === 1 && last) navigate({ name: "thread", id: last });
    else if (done > 0) { pushToast(`Imported ${done} sessions`); await find(); }
  };
  const addFolder = async (session: HistorySession) => {
    setBusy(historyKey(session));
    try { await api.addProject(session.cwd); await useWorkspace.getState().refreshAll(); await find(); }
    catch (failure) { pushToast(`Couldn't add the folder: ${toFailure(failure).message}`); }
    finally { setBusy(null); }
  };
  const projects = new Set((scan?.sessions ?? []).map((session) => session.cwd)).size;
  return (
    <>
      <BackBar title="Agent history import" onBack={onBack} />
      {scan === null ? (busy === "scan" ? <Loading label="Looking for sessions" rows={4} /> : null) : scan.sessions.length === 0 ? (
        <Empty title="No sessions found"><p>Orbyn didn’t find past sessions from your coding agents on this computer.</p><NativeButton size="sm" onClick={() => void find()}>Scan again</NativeButton></Empty>
      ) : (
        <>
          <div className="set-licence-bar">
            <span className="t3">Found {scan.sessions.length} sessions in {projects} projects</span>
            <span className="set-back-end">
              <NativeButton size="sm" disabled={busy !== null} onClick={() => setPicked(new Set(available.map(historyKey)))}>Select all</NativeButton>
              <NativeButton size="sm" disabled={busy !== null} onClick={() => void find()}>Scan again</NativeButton>
            </span>
          </div>
          <SessionPickTable
            label="Sessions"
            sessions={scan.sessions}
            picked={picked}
            disabled={busy !== null}
            canPick={(session) => session.importable && !session.thread_id}
            onToggle={(session, checked) => { const next = new Set(picked); if (checked) next.add(historyKey(session)); else next.delete(historyKey(session)); setPicked(next); }}
            project={(session) => session.thread_id ? <NativeButton size="sm" variant="ghost" onClick={() => navigate({ name: "thread", id: session.thread_id ?? "" })}>Open</NativeButton>
              : !session.importable ? (session.project_id
                ? <NativeButton size="sm" variant="ghost" onClick={() => navigate({ name: "trust", projectId: session.project_id ?? "", threadId: null })}>Trust folder</NativeButton>
                : <NativeButton size="sm" variant="ghost" disabled={busy !== null} onClick={() => void addFolder(session)}>Add folder</NativeButton>)
              : folderName(session.cwd)}
          />
          {scan.truncated ? <p className="setting-line-desc">Only the newest conversations are listed.</p> : null}
          <div className="set-tools set-tools-end">
            <NativeButton variant="primary" busy={busy === "import"} disabled={picked.size === 0 || busy !== null} onClick={() => void importPicked()}>
              Import {picked.size} {picked.size === 1 ? "session" : "sessions"}
            </NativeButton>
          </div>
        </>
      )}
    </>
  );
}
