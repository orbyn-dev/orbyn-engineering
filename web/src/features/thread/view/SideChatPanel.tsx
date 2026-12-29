import "../../../styles/thread/side-chat.css";
import { CornerUpLeft, Trash2, X } from "lucide-react";
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure, api } from "../api";
import type { Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { navigate, parseRoute } from "../../../product/state/route";
import { useThreadStream } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { engineById, useWorkspace } from "../../../product/state/workspace";
import { Button, IconButton } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Empty } from "../../../product/ui/states";
import { ThreadErrorBanner } from "../banners/ThreadBanners";
import { AskChief } from "../crew/AskChief";
import { ThreadScope } from "../messages/MessageActions";
import { Transcript } from "../Transcript";
import { readFamily, useFamily } from "../../family";
import { Composer } from "../composer/Composer";
import { canStartSide, closeSideChat, createSideChat, isSideOf, showSideChat, sideChatsOf } from "./sideChat";

export function SideThreadActions({ side }: { side: Thread }) {
  const parentId = side.lifecycle?.parent_thread_id;
  const parent = useWorkspace((state) => parentId ? state.threads[parentId] : undefined);
  if (!parent) return null;
  const leave = () => {
    const route = parseRoute(window.location.hash);
    if (route.name === "thread" && route.id === side.id) navigate({ name: "thread", id: parent.id });
  };
  return <SideChatActions side={side} parent={parent} leave={leave} />;
}

function SideChatActions({ side, parent, launch, leave }: { side: Thread; parent: Thread; launch?: ReactNode; leave?: () => void }) {
  const dropThread = useWorkspace((state) => state.dropThread);
  const pushToast = useUi((state) => state.pushToast);
  const [deleting, setDeleting] = useState(false);
  const used = side.last_run_state !== null || side.active_run !== null;
  const bringBack = () => {
    api.bringBack(side.id).then(
      () => pushToast("The thread gets this with your next message"),
      (failure: unknown) => pushToast(`Couldn't bring it back. ${toFailure(failure).message}`),
    );
  };
  return (
    <>
      <div className="side-chat-head" role="group" aria-label="Side chat actions">
        {launch}
        {side.lifecycle?.relation === "side" && <Button
          small
          tone="quiet"
          icon={<CornerUpLeft size={14} aria-hidden />}
          disabled={!used || parent.active_run !== null}
          title={parent.active_run ? "Available when the thread is idle" : undefined}
          onClick={bringBack}
        >
          Bring back
        </Button>}
        <Button small tone="quiet" icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(true)}>
          Delete
        </Button>
        <IconButton
          label="Close Side chat"
          onClick={() => {
            leave?.();
            closeSideChat();
          }}
        >
          <X size={14} aria-hidden />
        </IconButton>
      </div>
      {deleting ? (
        <ConfirmDialog
          title="Delete this side chat?"
          confirmLabel="Delete"
          tone="danger"
          onClose={() => setDeleting(false)}
          onConfirm={async () => {
            if (side.lifecycle?.relation === "side_chat") {
              const family = await readFamily(side.id);
              if (family.thread_id !== side.id || !family.threads.some((entry) => isSideOf(entry, parent) && entry.id === side.id)) {
                throw new ApiFailure("unexpected", "Couldn’t verify this side chat. Reload and try again.", 0);
              }
              if (family.threads.some((entry) => entry.lifecycle?.parent_thread_id === side.id)) {
                throw new ApiFailure("conflict", "This side chat has linked threads. Close it to keep those threads.", 409);
              }
            }
            await api.deleteThread(side.id);
            leave?.();
            dropThread(side);
            if (useUi.getState().sideChat === side.id) closeSideChat();
          }}
        >
          <p>Deleting this side chat removes its messages and checkpoints. The main chat and worktree changes stay.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}

function SideChat({ side, parent, launch }: { side: Thread; parent: Thread; launch: ReactNode }) {
  useThreadStream(side.id, side.active_run?.id ?? null);
  const engines = useWorkspace((state) => state.engines.data);
  return (
    <ThreadScope.Provider value={side.id}>
      <div className="side-chat" data-side-chat>
        <SideChatActions side={side} parent={parent} launch={launch} />
        <Transcript threadId={side.id} active={side.active_run !== null} activeRunId={side.active_run?.id ?? null} />
        {side.lifecycle?.relation === "side_chat" && !side.lifecycle.archived_at ? (
          <>
            {side.last_run_state === "failed" && <ThreadErrorBanner thread={side} />}
            <Composer thread={side} engine={engineById(engines, side.engine)} showContext={false} side keepSession />
          </>
        ) : <AskChief threadId={parent.id} sourceId={side.id} label="Side chat" detail={side.title} />}
      </div>
    </ThreadScope.Provider>
  );
}

/** One chip per side chat of this thread, each opening it. */
function SideChatChips({ parent, shown }: { parent: Thread; shown: string | null }) {
  const threads = useWorkspace((state) => state.threads);
  const chats = sideChatsOf(threads, parent.id).filter((chat) => chat.project_id === parent.project_id);
  if (chats.length === 0) return null;
  return (
    <div className="chips" role="group" aria-label="Side chats">
      {chats.map((chat, at) => (
        <button
          key={chat.id}
          type="button"
          className="chip"
          aria-pressed={chat.id === shown}
          title={chat.title}
          onClick={() => showSideChat(chat.id)}
        >
          {(chat.title !== "Side chat: " + parent.title && chat.title.trim().toLowerCase() !== "side chat" && chat.title.trim()) || `Side chat ${chats.length - at}`}
        </button>
      ))}
    </div>
  );
}

export function SideChatPanel({ parent }: { parent: Thread }) {
  const id = useUi((state) => state.sideChat);
  const side = useWorkspace((state) => (id ? state.threads[id] : undefined));
  const family = useFamily(parent.id);
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const request = useRef<AbortController | null>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const startBtnRef = useRef<HTMLButtonElement>(null);
  const pendingFocusRef = useRef<{ parentId: string; left: boolean } | null>(null);
  const { id: parentId, project_id: projectId } = parent;
  useEffect(() => {
    pendingFocusRef.current = null;
    return () => request.current?.abort();
  }, [parent.id]);
  useEffect(() => {
    if (!starting) return;
    const markLeft = (target: EventTarget | null) => {
      const pending = pendingFocusRef.current;
      if (!pending || !(target instanceof Node)) return;
      if (target === panelRef.current || target === startBtnRef.current) return;
      if (startBtnRef.current?.contains(target)) return;
      pending.left = true;
    };
    const onFocusIn = (event: FocusEvent) => markLeft(event.target);
    const onPointerDown = (event: PointerEvent) => markLeft(event.target);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [starting]);
  useEffect(() => {
    // Recover persisted chats missing from the main list. Never replace fresher live state.
    if (family.family?.thread_id !== parentId) return;
    for (const chat of family.family.threads) {
      const workspace = useWorkspace.getState();
      if (isSideOf(chat, { id: parentId, project_id: projectId }) && !workspace.threads[chat.id] && !workspace.missingThreads[chat.id]) {
        workspace.putThread(chat);
      }
    }
  }, [family.family, parentId, projectId]);
  const start = async () => {
    if (request.current) return;
    const ticket = new AbortController();
    request.current = ticket;
    pendingFocusRef.current = { parentId, left: false };
    setStarting(true);
    setError(null);
    try {
      const chat = await createSideChat(parent);
      if (!ticket.signal.aborted && useUi.getState().sideChat === id) showSideChat(chat.id);
    } catch (failure) {
      if (!ticket.signal.aborted) setError(toFailure(failure).message);
    } finally {
      request.current = null;
      if (!ticket.signal.aborted) setStarting(false);
    }
  };
  const shown = side && isSideOf(side, parent) ? side : null;
  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending || pending.parentId !== parentId) return;
    if (pending.left) {
      if (!starting) pendingFocusRef.current = null;
      return;
    }
    const active = document.activeElement;
    const outsidePanel = Boolean(
      active && active !== document.body && active !== document.documentElement && !panelRef.current?.contains(active),
    );
    if (outsidePanel) {
      pendingFocusRef.current = null;
      return;
    }
    if (starting) {
      if (!active || active === document.body || active === document.documentElement) {
        panelRef.current?.focus({ preventScroll: true });
      }
      return;
    }
    if (error) {
      pendingFocusRef.current = null;
      startBtnRef.current?.focus({ preventScroll: true });
      return;
    }
    if (shown) {
      pendingFocusRef.current = null;
      const input = panelRef.current?.querySelector<HTMLElement>(
        '[data-side-chat] textarea:not(:disabled), [data-side-chat] [contenteditable="true"]',
      );
      if (input) {
        input.focus({ preventScroll: true });
      } else {
        const fallback = panelRef.current?.querySelector<HTMLElement>("[data-side-chat] button:not(:disabled)") ?? panelRef.current;
        fallback?.focus({ preventScroll: true });
      }
    }
  }, [shown?.id, starting, error, parentId, shown]);
  const launch = canStartSide(parent) && (
    <Button ref={startBtnRef} small className="side-chat-start" tone={shown ? "quiet" : "primary"} disabled={starting} onClick={() => void start()}>
      {starting ? "Starting…" : shown ? "New side chat" : "Start a side chat"}
    </Button>
  );
  return (
    <div ref={panelRef} tabIndex={-1} className="side-chat-panel">
      <SideChatChips parent={parent} shown={shown?.id ?? null} />
      {error && <p role="alert">{error}</p>}
      {family.status === "error" && <Button small tone="quiet" onClick={family.reload}>Retry loading side chats</Button>}
      {shown ? (
        <SideChat key={shown.id} side={shown} parent={parent} launch={launch} />
      ) : (
        <Empty title="No side chat open">
          {launch ? <>Ask a separate question using this chat’s context. Only answers you choose go into your main draft.{launch}</> : "Open an active main chat to start a side chat."}
        </Empty>
      )}
    </div>
  );
}

export { closeSideChat };
