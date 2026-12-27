import { useLayoutEffect, useRef, useState } from "react";
import {
  discoverHarnessModels,
  type DiscoverHarnessModelsPayload,
  type DiscoverHarnessModelsResult,
  type HarnessModelSettings,
} from "../../../api/endpoints/harness";
import { formatHarnessError } from "./harnessPresets";

export function useHarnessDiscovery(
  route: DiscoverHarnessModelsPayload,
  model: string,
  enabled: string[],
  saved?: Record<string, HarnessModelSettings>,
) {
  const pending = useRef<AbortController | null>(null);
  const [listing, setListing] = useState<DiscoverHarnessModelsResult>();
  const [discoverError, setError] = useState<string | null>(null);
  const [discovering, setBusy] = useState(false);
  const [useSavedFacts, setUseSavedFacts] = useState(true);

  useLayoutEffect(() => {
    setBusy(false);
    setError(null);
    return () => pending.current?.abort();
  }, [route, model, enabled]);

  const lastRoute = useRef(route);
  useLayoutEffect(() => {
    if (route !== lastRoute.current) {
      setListing(undefined);
      setUseSavedFacts(false);
      lastRoute.current = route;
    }
  }, [route]);

  async function onFetchModels() {
    if (!route.endpoint_url) return setError("Enter an endpoint URL before fetching models.");
    if (pending.current && !pending.current.signal.aborted) return;
    const request = new AbortController();
    pending.current = request;
    setBusy(true);
    setError(null);
    try {
      const result = await discoverHarnessModels(route, request.signal);
      if (request.signal.aborted) return;
      if (result.error) setError(result.error);
      else setListing(result);
    } catch (error) {
      if (!request.signal.aborted) setError(formatHarnessError(error));
    } finally {
      if (pending.current === request) {
        pending.current = null;
        setBusy(false);
      }
    }
  }

  function settingsFor(ids: string[]) {
    const details = new Map(listing?.model_details?.map((row) => [row.id, row]));
    const entries = new Map<string, HarnessModelSettings>();
    for (const id of ids) {
      const previous = saved && Object.hasOwn(saved, id) ? saved[id] : undefined;
      const detected = details.get(id) ?? (useSavedFacts ? previous?.detected : undefined);
      if (previous || detected) entries.set(id, { ...previous, detected });
    }
    return Object.fromEntries(entries);
  }

  return {
    checklist: {
      discoveredModels: listing?.discovered_models ?? [],
      discoverUrl: listing?.models_probe_url ?? null,
      discoverError,
      discovering,
      onFetchModels,
    },
    settingsFor,
  };
}
