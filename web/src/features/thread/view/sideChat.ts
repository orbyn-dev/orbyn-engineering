import type { Thread } from "../../../api/types";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";

export const sideChatsOf = (threads: Record<string, Thread>, parentId: string) =>
  Object.values(threads)
    .filter((thread) => thread.lifecycle?.relation === "side" && thread.lifecycle.parent_thread_id === parentId)
    .sort((a, b) => b.created_at.localeCompare(a.created_at));

export function showSideChat(id: string) {
  useUi.getState().setPrefs({ sideChat: id });
  navigate({ name: "thread", id });
}

/** No run history does not rule out a draft, an upload, or a start in flight. Only confirmed Delete removes a chat. */
export function closeSideChat() {
  useUi.getState().setPrefs({ sideChat: null });
}
