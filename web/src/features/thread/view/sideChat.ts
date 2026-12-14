import { api } from "../api";
import type { Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";

export const sideChatsOf = (threads: Record<string, Thread>, parentId: string) =>
  Object.values(threads)
    .filter((thread) => thread.lifecycle?.relation === "side" && thread.lifecycle.parent_thread_id === parentId)
    .sort((a, b) => b.created_at.localeCompare(a.created_at));

export function showSideChat(id: string) {
  const { setPrefs, reopenPanelTab } = useUi.getState();
  // The panel starts with no tab: the Side chat tab opens, takes focus and shows the panel.
  setPrefs({ sideChat: id });
  reopenPanelTab("side");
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

/** Closes the open chat; the tab stays. One you never used goes with it, since nothing would find it again. */
export function closeSideChat() {
  const { sideChat, setPrefs } = useUi.getState();
  const { threads, dropThread } = useWorkspace.getState();
  const side = sideChat ? threads[sideChat] : undefined;
  setPrefs({ sideChat: null });
  if (side && side.active_run === null && side.last_run_state === null) {
    dropThread(side);
    void api.deleteThread(side.id).catch(() => undefined);
  }
}
