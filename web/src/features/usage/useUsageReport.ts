import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, type ApiFailure } from "./api";
import type { UsageReport } from "../../api/types";
import { readKept, writeKept } from "../../lib/keptData";
import { toFailure } from "../../lib/useAsync";
import type { UsageDays } from "./usageModel";

const keptKey = (days: UsageDays, device: string) => `usage:${days}:${device}`;
const keptReport = (days: UsageDays, device: string) => readKept<UsageReport>(keptKey(days, device)) ?? null;

interface ReportState {
  scope: { days: UsageDays; device: string };
  data: UsageReport | null;
  pending: boolean;
  error: ApiFailure | null;
}

/** A refresh can retain only this period's report. POST is not abortable, so
 * generations fence its result independently of GET cancellation. */
export function useUsageReport(days: UsageDays, device = "all") {
  const scope = useMemo(() => ({ days, device }), [days, device]);
  const [state, setState] = useState<ReportState>(() => ({ scope, data: keptReport(days, device), pending: true, error: null }));
  const activeScope = useRef<typeof scope | null>(scope);
  const generation = useRef(0);
  const controller = useRef<AbortController | null>(null);

  useLayoutEffect(() => {
    activeScope.current = scope;
    return () => {
      activeScope.current = null;
      generation.current += 1;
      controller.current?.abort();
    };
  }, [scope]);

  const load = useCallback(async (force: boolean) => {
    if (activeScope.current !== scope) return;
    const id = ++generation.current;
    controller.current?.abort();
    const abort = new AbortController();
    controller.current = abort;
    setState((previous) => ({
      scope, data: previous.scope === scope ? previous.data : keptReport(scope.days, scope.device), pending: true, error: null,
    }));
    try {
      const deviceParam = scope.device === "all" ? undefined : scope.device;
      const data = await (force ? api.refreshUsage(scope.days, deviceParam) : api.usage(scope.days, abort.signal, deviceParam));
      if (generation.current === id) {
        writeKept(keptKey(scope.days, scope.device), data);
        setState({ scope, data, pending: false, error: null });
      }
    } catch (failure) {
      if (generation.current !== id) return;
      setState((previous) => ({ ...previous, pending: false, error: toFailure(failure) }));
    }
  }, [scope]);

  useEffect(() => { void load(false); }, [load]);

  // Resource identity changes during render; an old period is never shown even
  // in the interval before the new request's effect starts.
  const current = state.scope === scope ? state : { scope, data: keptReport(days, device), pending: true, error: null };
  return {
    ...current,
    reload: () => load(false),
    refresh: () => load(true),
  };
}
