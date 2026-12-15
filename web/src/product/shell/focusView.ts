import { create } from "zustand";
import type { Thread } from "../../api/types";
import type { LayoutWidth } from "../../lib/useLayout";

export function canFocusChat(thread: Thread | undefined, layout: LayoutWidth): boolean {
  return !!thread && layout !== "phone" && layout !== "small" && !thread.lifecycle?.archived_at
    && !["side", "subagent", "crew"].includes(thread.lifecycle?.relation ?? "");
}

/** Temporary visibility override. Never write either pane's saved state. */
export const useFocusView = create<{
  active: boolean;
  threadId: string | null;
  toggle(id: string): void;
  leave(): void;
}>((set) => ({
  active: false,
  threadId: null,
  toggle: (id) => set((state) => ({ active: !state.active, threadId: state.active ? null : id })),
  leave: () => set({ active: false, threadId: null }),
}));
