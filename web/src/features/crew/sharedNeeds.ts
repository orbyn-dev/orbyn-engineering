import { createContext, useContext } from "react";
import type { NeedsState } from "./needsyou/useNeedsYou";

/** The one Needs you read of the window, shared by the Inbox and the sidebar's count. */
export interface SharedNeeds {
  project: string | null;
  inboxProject: string | null;
  state: NeedsState;
  requestId?: string;
  setRequestId(id?: string): void;
}

export const SharedNeedsContext = createContext<SharedNeeds | null>(null);

/** The window's shared read, or null where none is mounted (the caller then reads for itself). */
export const useSharedNeeds = (): SharedNeeds | null => useContext(SharedNeedsContext);
