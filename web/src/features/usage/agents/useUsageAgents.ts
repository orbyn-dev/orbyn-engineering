import { useCallback, useEffect, useRef, useState } from "react";
import type { AgentUsagePage } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { api, type ApiFailure } from "../api";
import type { UsageDays } from "../usageModel";

interface AgentsState {
  days: UsageDays | null;
  engine: string | null;
  data: AgentUsagePage | null;
  pending: boolean;
  error: ApiFailure | null;
}

/**
 * Per-agent totals over effective local request rows. Local only: a peer snapshot carries no bot
 * attribution. `engine` narrows to one engine family (the overview's provider filter). A refresh
 * of the usage report reads the current rows again.
 */
export function useUsageAgents(active: boolean, days: UsageDays, engine: string | null, usagePending: boolean) {
  const [state, setState] = useState<AgentsState>({ days: null, engine: null, data: null, pending: false, error: null });
  const [tick, setTick] = useState(0);
  const generation = useRef(0);

  useEffect(() => {
    if (!active || usagePending) return;
    const id = ++generation.current;
    const controller = new AbortController();
    setState((previous) => ({
      days,
      engine,
      data: previous.days === days && previous.engine === engine ? previous.data : null,
      pending: true,
      error: null,
    }));
    api
      .usageAgents(days, engine ?? undefined, controller.signal)
      .then((data) => {
        if (generation.current === id) setState({ days, engine, data, pending: false, error: null });
      })
      .catch((failure: unknown) => {
        if (generation.current !== id || controller.signal.aborted) return;
        setState((previous) => ({
          days,
          engine,
          data: previous.days === days && previous.engine === engine ? previous.data : null,
          pending: false,
          error: toFailure(failure),
        }));
      });
    return () => {
      generation.current += 1;
      controller.abort();
    };
  }, [active, days, engine, usagePending, tick]);

  const reload = useCallback(() => setTick((value) => value + 1), []);
  const current =
    active && state.days === days && state.engine === engine
      ? state
      : { days, engine, data: null, pending: active && !usagePending, error: null };
  return {
    data: active ? current.data : null,
    pending: active && current.pending,
    error: active && current.days === days && current.engine === engine ? current.error : null,
    reload,
  };
}