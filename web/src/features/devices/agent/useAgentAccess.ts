/**
 * The one access read the H27 surfaces share. It is a Local read, so it works without the person key; a `404` means an
 * older service with no route and is answered as the Planned note, never as an error. The read runs on open and again
 * when the person comes back to the window or the tab becomes visible (docs/devices.md defines no event or poll for this
 * route; only the shim's own token route long-polls). After an answer the answer's state is used as the re-read.
 */
import { useEffect } from "react";
import { useAsync } from "../../../lib/useAsync";
import { agentApi, agentRouteMissing, useAgentApiVersion, type AgentAccessState } from "../agentApi";

export type AgentAccessRead =
  | { state: AgentAccessState; planned: false }
  | { state: null; planned: true };

async function readAgentAccess(signal: AbortSignal): Promise<AgentAccessRead> {
  try {
    return { state: await agentApi().read(signal), planned: false };
  } catch (error) {
    if (!agentRouteMissing(error)) throw error;
    // Older service: no agent-access route. The Planned note is the answer and no other client is asked.
    return { state: null, planned: true };
  }
}

/** The access state for one open panel, with `scope` when two panels of one screen read beside each other. */
export function useAgentAccess(scope = "") {
  const seen = useAgentApiVersion();
  const read = useAsync(`agent-access:${seen}:${scope}`, (signal) => readAgentAccess(signal));
  const refresh = read.refreshQuietly;

  useEffect(() => {
    const onActive = () => {
      if (document.visibilityState !== "hidden") refresh();
    };
    window.addEventListener("focus", onActive);
    document.addEventListener("visibilitychange", onActive);
    return () => {
      window.removeEventListener("focus", onActive);
      document.removeEventListener("visibilitychange", onActive);
    };
  }, [refresh]);

  return read;
}
