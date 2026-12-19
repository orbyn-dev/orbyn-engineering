import { createContext, useContext, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useRoute } from "../../../product/state/route";
import { useRepo } from "../autopilot/approvals/AutonomyAreas";
import { useCrewFlag } from "../flow/live/useCrewFlag";
import { refreshNeedsYou, useNeedsYou, type NeedsState } from "./useNeedsYou";

export { refreshNeedsYou };

/** The one Needs you read of the window, shared by the Inbox and the sidebar's count, so both always show the same number. */
interface Shared {
  project: string | null;
  inboxProject: string | null;
  state: NeedsState;
  requestId?: string;
  setRequestId(id?: string): void;
}
const Context = createContext<Shared | null>(null);

/**
 * Mounted once above the shell. Reads nothing while Crew Preview is off or not known.
 *
 * The flag is the one the app read at start (`useCrewFlag`), never a Crew route: with Preview off a Crew route answers 404, which the
 * browser logs as an error. That read is part of the boot's own info, so the shell's first render already knows the answer and the
 * children keep their place; a route read would answer after the shell was up and move them under `Live`, remounting its subtree.
 */
export function NeedsYouShared({ children }: { children: ReactNode }) {
  return useCrewFlag() ? <Live>{children}</Live> : <>{children}</>;
}

function Live({ children }: { children: ReactNode }) {
  const repo = useRepo();
  const route = useRoute();
  // Crew and Activity use the work context even when Inbox itself is global.
  const project = repo === "loading" || repo === null ? null : repo.id;
  const entry = route.name === "crew" && route.tab === "inbox" ? route.repo ?? null : undefined;
  // Keep the scope the person last chose in the Inbox so the sidebar's Inbox row returns there.
  const [last, setLast] = useState<string | null>(null);
  const inboxProject = entry === undefined ? last : entry;
  // Only an Inbox address scopes the shared read; elsewhere every project's rows stay available.
  const state = useNeedsYou(entry ?? null);
  const previous = useRef(entry);
  // The provider survives route changes. Recheck before the cached empty state can paint.
  useLayoutEffect(() => {
    if (entry !== undefined) {
      setLast(entry);
      if (previous.current !== entry && state.status !== "loading" && !(state.status === "ready" && state.checking)) state.retry();
    }
    previous.current = entry;
  }, [entry, state]);
  // The shell remounts the screen on every address change. Keep the pending focus target above it.
  const [requestId, setRequestId] = useState<string>();
  const value = useMemo<Shared>(
    () => ({ project, inboxProject, state, requestId, setRequestId }),
    [project, inboxProject, state, requestId],
  );
  return <Context.Provider value={value}>{children}</Context.Provider>;
}

/** The window's shared read, or null where none is mounted (the caller then reads for itself). */
export const useSharedNeeds = (): Shared | null => useContext(Context);
