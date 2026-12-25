import { useStore } from "zustand";
import type { CodeSession } from "../session/codeSession";

/** Subscribes Workbench only to the session store fields it renders, ignoring sidebar-only state such as `expanded` and `query`. */
export function useWorkbenchSessionState(session: CodeSession) {
  const docs = useStore(session.store, (s) => s.docs);
  const hasClosedTabs = useStore(session.store, (s) => s.closedTabs.length > 0);
  const active = useStore(session.store, (s) => s.active);
  const second = useStore(session.store, (s) => s.second);
  const tool = useStore(session.store, (s) => s.tool);
  const diff = useStore(session.store, (s) => s.diff);
  const terminal = useStore(session.store, (s) => s.terminal);
  const width = useStore(session.store, (s) => s.width);
  const loading = useStore(session.store, (s) => s.loading);
  const error = useStore(session.store, (s) => s.error);
  const version = useStore(session.store, (s) => s.version);
  const recoveryLimited = useStore(session.store, (s) => s.recoveryLimited);
  return {
    docs,
    hasClosedTabs,
    active,
    second,
    tool,
    diff,
    terminal,
    width,
    loading,
    error,
    version,
    recoveryLimited,
  };
}
