import { create } from "zustand";
import { parseRoute } from "../../../product/state/route";
import type { BotSessionFocusStore } from "./types";

/** Tracks the currently focused bot session from sidebar/thread navigation. */
export const useBotSessionFocus = create<BotSessionFocusStore>((set) => ({
  focused: null,
  focus: (session) => set({ focused: session }),
  clear: () => set({ focused: null }),
}));

if (typeof window !== "undefined") {
  window.addEventListener("hashchange", () => {
    const { focused, clear } = useBotSessionFocus.getState();
    if (!focused) return;
    const route = parseRoute(window.location.hash);
    if (focused.threadId && route.name === "thread" && route.id === focused.threadId) return;
    clear();
  });
}
