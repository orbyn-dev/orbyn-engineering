import { useStore } from "zustand";
import type { CodeSession } from "../session/codeSession";

/** Explorer expansion, search typing and terminal IDs belong to their own tools. */
export function useWorkbenchState(store: CodeSession["store"]) {
  return {
    docs: useStore(store, (state) => state.docs),
    closedTabs: useStore(store, (state) => state.closedTabs),
    active: useStore(store, (state) => state.active),
    second: useStore(store, (state) => state.second),
    tool: useStore(store, (state) => state.tool),
    diff: useStore(store, (state) => state.diff),
    terminal: useStore(store, (state) => state.terminal),
    width: useStore(store, (state) => state.width),
    loading: useStore(store, (state) => state.loading),
    error: useStore(store, (state) => state.error),
    version: useStore(store, (state) => state.version),
    recoveryLimited: useStore(store, (state) => state.recoveryLimited),
  };
}
