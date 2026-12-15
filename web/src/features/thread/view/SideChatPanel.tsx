import { CornerUpLeft, Plus, Trash2, X } from "lucide-react";
import { useState } from "react";
import { api } from "../api";
import type { Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { navigate, parseRoute } from "../../../product/state/route";
import { useThreadStream } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { engineById, useWorkspace } from "../../../product/state/workspace";
import { Button, IconButton } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Empty } from "../../../product/ui/states";
import { Composer } from "../composer/Composer";
import { ThreadScope } from "../messages/MessageActions";
import { Transcript } from "../Transcript";
import { closeSideChat, openSideChat, showSideChat, sideChatsOf } from "./sideChat";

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

function SideChatActions({ side, parent, leave }: { side: Thread; parent: Thread; leave?: () => void }) {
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
        <Button
          small
          tone="quiet"
          icon={<CornerUpLeft size={14} aria-hidden />}
          disabled={!used || parent.active_run !== null}
          title={parent.active_run ? "Available when the thread is idle" : undefined}
          onClick={bringBack}
        >
          Bring back
        </Button>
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
            await api.deleteThread(side.id);
            leave?.();
            dropThread(side);
            useUi.getState().setPrefs({ sideChat: null });
          }}
        >
          <p>Its messages are removed. The thread is not changed.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}

function SideChat({ side, parent }: { side: Thread; parent: Thread }) {
  useThreadStream(side.id);
  const engines = useWorkspace((state) => state.engines.data);
  return (
    <ThreadScope.Provider value={side.id}>
      <div className="side-chat" data-side-chat>
        <SideChatActions side={side} parent={parent} />
        <Transcript threadId={side.id} active={side.active_run !== null} activeRunId={side.active_run?.id ?? null} />
        <Composer thread={side} engine={engineById(engines, side.engine)} showContext={false} side />
      </div>
    </ThreadScope.Provider>
  );
}

/** One chip per side chat of this thread, each opening it, and a + for another. */
function SideChatChips({ parent, shown }: { parent: Thread; shown: string | null }) {
  const threads = useWorkspace((state) => state.threads);
  const chats = sideChatsOf(threads, parent.id);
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
          {chat.title.trim() || `Side chat ${chats.length - at}`}
        </button>
      ))}
      <IconButton label="New side chat" onClick={() => void openSideChat(parent, null)}>
        <Plus size={14} aria-hidden />
      </IconButton>
    </div>
  );
}

export function SideChatPanel({ parent }: { parent: Thread }) {
  const id = useUi((state) => state.sideChat);
  const side = useWorkspace((state) => (id ? state.threads[id] : undefined));
  const chips = <SideChatChips parent={parent} shown={side && side.lifecycle?.parent_thread_id === parent.id ? side.id : null} />;
  if (!side || side.lifecycle?.parent_thread_id !== parent.id) {
    return (
      <div className="side-chat-panel">
        {chips}
        <Empty title="No side chat open">
          <Button small onClick={() => void openSideChat(parent, null)}>
            Start a side chat
          </Button>
        </Empty>
      </div>
    );
  }
  return (
    <div className="side-chat-panel">
      {chips}
      <SideChat key={side.id} side={side} parent={parent} />
    </div>
  );
}

export { closeSideChat };
