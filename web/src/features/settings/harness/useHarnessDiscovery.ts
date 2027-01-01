import { useLayoutEffect, useRef, useState } from "react";
import {
  discoverHarnessModels,
  type DiscoverHarnessModelsPayload,
  type DiscoverHarnessModelsResult,
  type HarnessModelSettings,
} from "../../../api/endpoints/harness";
import { formatHarnessError, scrubHarnessSecret } from "./harnessPresets";

function sameRoute(a: DiscoverHarnessModelsPayload, b: DiscoverHarnessModelsPayload) {
  const left = a.extra_headers ?? {};
  const right = b.extra_headers ?? {};
  return a.protocol === b.protocol && a.url_mode === b.url_mode && a.endpoint_url === b.endpoint_url
    && a.auth_mode === b.auth_mode && a.credential_ref === b.credential_ref
    && a.profile_id === b.profile_id && a.explicit_local_trust === b.explicit_local_trust
    && Object.keys(left).length === Object.keys(right).length
    && Object.entries(left).every(([name, value]) => Object.hasOwn(right, name) && right[name] === value);
}

export function useHarnessDiscovery(
  route: DiscoverHarnessModelsPayload,
  model: string,
  enabled: string[],
  saved?: Record<string, HarnessModelSettings>,
  revision = "",
  savedRoute?: DiscoverHarnessModelsPayload,
) {
  const pending = useRef<AbortController | null>(null);
  const [original] = useState(() => ({ route: { ...(savedRoute ?? route), api_key: undefined }, revision }));
  const [invalidated, setInvalidated] = useState(false);
  const [preview, setPreview] = useState<{ route: DiscoverHarnessModelsPayload; result: DiscoverHarnessModelsResult }>();
  const listing = preview && sameRoute(preview.route, route) ? preview.result : undefined;
  const [discoverError, setError] = useState<string | null>(null);
  const [discovering, setBusy] = useState(false);
  const useSavedFacts = !invalidated && !route.api_key && original.revision === revision && sameRoute(original.route, route);

  function invalidateCredential() {
    pending.current?.abort();
    setPreview(undefined);
    setInvalidated(true);
  }

  // Never retain the write-only key in a preview or reuse results across rotations.
  useLayoutEffect(() => {
    setPreview(undefined);
  }, [route.api_key, revision]);

  useLayoutEffect(() => {
    setBusy(false);
    setError(null);
    return () => pending.current?.abort();
  }, [route, model, enabled, revision]);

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
      if (result.error) setError(scrubHarnessSecret(result.error, route.api_key));
      else setPreview({ route: { ...route, api_key: undefined }, result });
    } catch (error) {
      if (!request.signal.aborted) setError(formatHarnessError(error, route.api_key));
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
    invalidateCredential,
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
