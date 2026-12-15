import { api } from "../api";
import type { Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";

export const sideChatsOf = (threads: Record<string, Thread>, parentId: string) =>
  Object.values(threads)
    .filter((thread) => thread.lifecycle?.relation === "side" && thread.lifecycle.parent_thread_id === parentId)
    .sort((a, b) => b.created_at.localeCompare(a.created_at));

export function showSideChat(id: string) {
  useUi.getState().setPrefs({ sideChat: id });
  navigate({ name: "thread", id });
}

/** Starts from what the thread knows; the thread itself keeps working. */
export async function openSideChat(parent: Thread, question: string | null) {
  const ui = useUi.getState();
  try {
    const side = await api.startSideChat(parent.id);
    useWorkspace.getState().putThread(side);
    showSideChat(side.id);
    if (question) {
      const run = await api.startRun(side.id, question);
      useThreadLogs.getState().addPrompt(side.id, { runId: run.id, text: question });
      void useWorkspace.getState().refreshThread(side.id);
    }
  } catch (failure) {
    ui.pushToast(`Couldn't start a side chat. ${toFailure(failure).message}`);
  }
}

/** No run history does not rule out a draft, an upload, or a start in flight. Only confirmed Delete removes a chat. */
export function closeSideChat() {
  useUi.getState().setPrefs({ sideChat: null });
}
