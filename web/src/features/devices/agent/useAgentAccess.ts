/**
 * The one access read the H27 surfaces share. It is a Local read, so it works without the person key; a `404` means an
 * older service with no route and is answered as the Planned note, never as an error. The read runs on open and again
 * when the person comes back to the window or the tab becomes visible (docs/devices.md defines no event or poll for this
 * route; only the shim's own token route long-polls). After an answer the answer's state is used as the re-read.
 */
import { useCallback, useEffect, useRef } from "react";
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

/**
 * The readers on one screen share one request: an answer one of them makes is handed to the others, so the card in the
 * Devices panel and the card in the thread (and the tab's count) resolve the same request and never leave a second copy.
 */
const readers = new Set<(from: object, data: AgentAccessRead) => void>();

/**
 * The access state for one open panel, with `scope` when two panels of one screen read beside each other. With `on`
 * false it asks nothing and answers Planned, so a caller that is not shown yet costs no read.
 */
export function useAgentAccess(scope = "", on = true) {
  const seen = useAgentApiVersion();
  const read = useAsync(`agent-access:${seen}:${scope}:${on}`, (signal) => (on ? readAgentAccess(signal) : Promise.resolve<AgentAccessRead>({ state: null, planned: true })));
  const refresh = read.refreshQuietly;
  const own = useRef({});
  const apply = read.setData;
  const setData = useCallback((data: AgentAccessRead) => {
    apply(data);
    for (const reader of readers) reader(own.current, data);
  }, [apply]);

  useEffect(() => {
    if (!on) return undefined;
    const reader = (from: object, data: AgentAccessRead) => {
      if (from !== own.current) apply(data);
    };
    readers.add(reader);
    return () => { readers.delete(reader); };
  }, [apply, on]);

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

  return { ...read, setData };
}
