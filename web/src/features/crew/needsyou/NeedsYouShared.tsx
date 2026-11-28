import { createContext, useContext, type ReactNode } from "react";
import { useCrewPreview } from "../autopilot/approvals/useCrew";
import { useRepo } from "../autopilot/approvals/AutonomyAreas";
import { useNeedsYou, type NeedsState } from "./useNeedsYou";

/** The one Needs you read of the window, shared by the Inbox and the sidebar's count, so both always show the same number. */
interface Shared {
  project: string | null;
  state: NeedsState;
}
const Context = createContext<Shared | null>(null);

/** Mounted once above the shell. Reads nothing while Crew Preview is off or not known. */
export function NeedsYouShared({ children }: { children: ReactNode }) {
  return useCrewPreview() ? <Live>{children}</Live> : <>{children}</>;
}

function Live({ children }: { children: ReactNode }) {
  const repo = useRepo();
  const project = repo === "loading" || repo === null ? null : repo.id;
  const state = useNeedsYou(project);
  return <Context.Provider value={{ project, state }}>{children}</Context.Provider>;
}

/** The window's shared read, or null where none is mounted (the caller then reads for itself). */
export const useSharedNeeds = (): Shared | null => useContext(Context);
