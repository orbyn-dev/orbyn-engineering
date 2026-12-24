import { useCallback, useEffect, useRef, useState } from "react";
import type { ExplorerWorktrees } from "../../../generated/ExplorerWorktrees";
import { codeRoots } from "../api";
import { errorText, pruneWorktreeSessions } from "./codeSession";

export type CodeRootsData = { repo?: string; rows: ExplorerWorktrees; refresh: number };

/**
 * Flight-managed `codeRoots` loader for `IdeWorkspace`:
 * - Initial mount, repo switches, and passive refreshes (SSE / AWAKE / run state) use cached reads (`refresh = false`).
 * - Explicit user refresh passes `refresh = true` and preempts an in-flight passive read, while never being aborted
 *   or re-sent with `?refresh=1` by a concurrent passive SSE event (which instead queues one trailing cached read).
 */
export function useCodeRoots(projectId: string, repo: string | undefined, trusted: boolean) {
  const [data, setData] = useState<CodeRootsData | null>(null);
  const [message, setMessage] = useState("");
  const flightRef = useRef({
    abort: null as AbortController | null,
    inFlightHard: false,
    queuedSoft: false,
    queuedHard: false,
    appliedHard: 0,
    hardTarget: 0,
  });

  const fetchRoots = useCallback((forceRefresh: boolean, refreshMark: number) => {
    if (!trusted) return;
    const flight = flightRef.current;
    if (flight.abort) {
      if (forceRefresh) {
        if (flight.inFlightHard) {
          flight.queuedHard = true;
          flight.hardTarget = Math.max(flight.hardTarget, refreshMark);
          return;
        }
        flight.abort.abort();
        flight.abort = null;
      } else {
        flight.queuedSoft = true;
        return;
      }
    }
    const ctrl = new AbortController();
    flight.abort = ctrl;
    flight.inFlightHard = forceRefresh;
    if (forceRefresh) flight.queuedHard = false;
    else flight.queuedSoft = false;

    const req = forceRefresh
      ? codeRoots(projectId, repo, ctrl.signal, true)
      : codeRoots(projectId, repo, ctrl.signal);
    void req.then((result) => {
      if (ctrl.signal.aborted) return;
      if (forceRefresh) flight.appliedHard = Math.max(flight.appliedHard, refreshMark);
      pruneWorktreeSessions(projectId, repo, result.worktrees);
      setMessage("");
      setData({ repo, rows: result, refresh: flight.appliedHard });
    }).catch((error) => {
      // Keep the mounted Workbench alive on transient refresh failures instead of wiping data.
      if (!ctrl.signal.aborted) {
        if (forceRefresh) flight.appliedHard = Math.max(flight.appliedHard, refreshMark);
        setMessage(errorText(error));
      }
    }).finally(() => {
      if (flight.abort !== ctrl) return;
      flight.abort = null;
      flight.inFlightHard = false;
      if (ctrl.signal.aborted) return;
      if (flight.queuedHard) {
        flight.queuedHard = false;
        flight.queuedSoft = false;
        fetchRoots(true, flight.hardTarget);
      } else if (flight.queuedSoft) {
        flight.queuedSoft = false;
        fetchRoots(false, flight.appliedHard);
      }
    });
  }, [projectId, repo, trusted]);

  useEffect(() => {
    const flight = flightRef.current;
    setMessage("");
    flight.hardTarget = flight.appliedHard;
    if (trusted) fetchRoots(false, flight.appliedHard);
    return () => {
      flight.abort?.abort();
      flight.abort = null;
      flight.inFlightHard = false;
      flight.queuedSoft = false;
      flight.queuedHard = false;
      flight.hardTarget = flight.appliedHard;
    };
  }, [fetchRoots, trusted]);

  const triggerSoftRefresh = useCallback(() => {
    fetchRoots(false, flightRef.current.appliedHard);
  }, [fetchRoots]);

  const triggerHardRefresh = useCallback(() => {
    if (!trusted) return;
    const flight = flightRef.current;
    flight.hardTarget = Math.max(flight.appliedHard, flight.hardTarget) + 1;
    fetchRoots(true, flight.hardTarget);
  }, [fetchRoots, trusted]);

  return { data, setData, message, setMessage, triggerSoftRefresh, triggerHardRefresh };
}
