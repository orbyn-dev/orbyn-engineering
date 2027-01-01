import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { UsageRequestPage } from "../../api/types";
import { toFailure } from "../../lib/useAsync";
import { api, type ApiFailure } from "./api";
import type { UsageDays } from "./usageModel";

export type UsageRequestsErrorSource = "load" | "more";

interface RequestsState {
  days: UsageDays | null;
  data: UsageRequestPage | null;
  pending: boolean;
  loadingMore: boolean;
  error: ApiFailure | null;
  errorSource: UsageRequestsErrorSource | null;
}

/**
 * Request-level usage rows for the Tokens and Cost readings. Local only: a peer's requests are
 * not synced, so the page shows the aggregate for a peer and says request detail is local.
 * A refresh of the usage report (pending goes false) reads the current rows again.
 */
export function useUsageRequests(active: boolean, days: UsageDays, usagePending: boolean) {
  const [state, setState] = useState<RequestsState>({
    days: null,
    data: null,
    pending: false,
    loadingMore: false,
    error: null,
    errorSource: null,
  });
  const generation = useRef(0);
  const cursorOwner = useRef<RequestsState | null>(null);

  // Only the committed page can issue a request. A revisited period can have a different cursor.
  useLayoutEffect(() => {
    if (!active || usagePending || state.pending || state.loadingMore || state.days !== days) return;
    cursorOwner.current = state;
    return () => { cursorOwner.current = null; };
  }, [active, days, state, usagePending]);

  useEffect(() => {
    if (!active || usagePending) return;
    const id = ++generation.current;
    const controller = new AbortController();
    setState((previous) => ({
      days,
      data: previous.days === days ? previous.data : null,
      pending: true,
      loadingMore: false,
      error: null,
      errorSource: null,
    }));
    api
      .usageRequests(days, undefined, controller.signal)
      .then((data) => {
        if (generation.current === id) {
          setState({ days, data, pending: false, loadingMore: false, error: null, errorSource: null });
        }
      })
      .catch((failure: unknown) => {
        if (generation.current !== id || controller.signal.aborted) return;
        setState((previous) => ({
          days,
          data: previous.days === days ? previous.data : null,
          pending: false,
          loadingMore: false,
          error: toFailure(failure),
          errorSource: "load",
        }));
      });
    return () => {
      generation.current += 1;
      controller.abort();
    };
  }, [active, days, usagePending]);

  const loadMore = useCallback(async () => {
    if (cursorOwner.current !== state || state.data === null || state.data.next_before === null) return;
    // Claim synchronously, before React renders the loading state.
    cursorOwner.current = null;
    const id = generation.current;
    const before = state.data.next_before;
    setState((previous) => ({ ...previous, loadingMore: true, error: null, errorSource: null }));
    try {
      const page = await api.usageRequests(days, before);
      if (generation.current !== id) return;
      setState((previous) => {
        if (previous.data === null || previous.days !== days) return previous;
        const seen = new Set(previous.data.requests.map((row) => row.id));
        const fresh = page.requests.filter((row) => !seen.has(row.id));
        return {
          ...previous,
          loadingMore: false,
          error: null,
          errorSource: null,
          data: {
            ...page,
            requests: [...previous.data.requests, ...fresh],
            total: Math.max(previous.data.total, page.total),
          },
        };
      });
    } catch (failure) {
      if (generation.current !== id) return;
      setState((previous) => ({ ...previous, loadingMore: false, error: toFailure(failure), errorSource: "more" }));
    }
  }, [days, state]);

  const current =
    active && state.days === days
      ? state
      : {
          days,
          data: null,
          pending: active && usagePending === false && state.days !== days,
          loadingMore: false,
          error: null,
          errorSource: null,
        };
  return {
    data: active ? current.data : null,
    pending: active && (current.pending || (usagePending === false && current.days !== days)),
    loadingMore: active ? current.loadingMore : false,
    error: active ? current.error : null,
    errorSource: active ? current.errorSource : null,
    loadMore,
  };
}
