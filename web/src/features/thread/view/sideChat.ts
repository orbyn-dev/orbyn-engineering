import type { Thread } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ApiFailure, api } from "../api";
import { isHistoricalRecord } from "../crew/AskChief";

export function canStartSide(parent: Thread) {
  return !isHistoricalRecord(parent) && parent.lifecycle?.relation !== "side_chat"
    && !parent.lifecycle?.archived_at && !parent.project_removed && !parent.imported_at;
}

export function isSideOf(thread: Thread, parent: Pick<Thread, "project_id" | "id">) {
  return thread.project_id === parent.project_id && thread.lifecycle?.parent_thread_id === parent.id
    && (thread.lifecycle.relation === "side" || thread.lifecycle.relation === "side_chat");
}

export const sideChatsOf = (threads: Record<string, Thread>, parentId: string) =>
  Object.values(threads)
    .filter((thread) => (thread.lifecycle?.relation === "side" || thread.lifecycle?.relation === "side_chat") && thread.lifecycle.parent_thread_id === parentId)
    .sort((a, b) => b.created_at.localeCompare(a.created_at));

export function showSideChat(id: string) {
  useUi.getState().setPrefs({ sideChat: id });
}

export async function createSideChat(parent: Thread) {
  const chat = await api.startSideChat(parent.id);
  if (!isSideOf(chat, parent) || chat.lifecycle?.relation !== "side_chat") {
    throw new ApiFailure("unexpected", "The service returned an unexpected side chat.", 0);
  }
  useWorkspace.getState().putThread(chat);
  return chat;
}

/** No run history does not rule out a draft, an upload, or a start in flight. Only confirmed Delete removes a chat. */
export function closeSideChat() {
  useUi.getState().setPrefs({ sideChat: null });
}
