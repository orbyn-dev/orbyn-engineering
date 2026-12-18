import { useCallback, useEffect, useRef, useState } from "react";
import type { UsageSessionPage } from "../../api/types";
import { toFailure } from "../../lib/useAsync";
import { api, type ApiFailure } from "./api";
import type { UsageDays } from "./usageModel";

interface SessionsState {
  days: UsageDays | null;
  data: UsageSessionPage | null;
  pending: boolean;
  error: ApiFailure | null;
}

/**
 * Per-session usage over the selected window, from effective request rows. Local only: a peer's
 * request detail is not synced. A refresh of the usage report reads the current rows again.
 */
export function useUsageSessions(active: boolean, days: UsageDays, usagePending: boolean) {
  const [state, setState] = useState<SessionsState>({ days: null, data: null, pending: false, error: null });
  const [tick, setTick] = useState(0);
  const generation = useRef(0);

  useEffect(() => {
    if (!active || usagePending) return;
    const id = ++generation.current;
    const controller = new AbortController();
    setState((previous) => ({
      days,
      data: previous.days === days ? previous.data : null,
      pending: true,
      error: null,
    }));
    api
      .usageSessions(days, undefined, controller.signal)
      .then((data) => {
        if (generation.current === id) setState({ days, data, pending: false, error: null });
      })
      .catch((failure: unknown) => {
        if (generation.current !== id || controller.signal.aborted) return;
        setState((previous) => ({
          days,
          data: previous.days === days ? previous.data : null,
          pending: false,
          error: toFailure(failure),
        }));
      });
    return () => {
      generation.current += 1;
      controller.abort();
    };
  }, [active, days, usagePending, tick]);

  const reload = useCallback(() => setTick((value) => value + 1), []);
  const current =
    active && state.days === days ? state : { days, data: null, pending: active && !usagePending, error: null };
  return {
    data: active ? current.data : null,
    pending: active && current.pending,
    error: active && current.days === days ? current.error : null,
    reload,
  };
}
