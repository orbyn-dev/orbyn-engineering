import type {
  DiscoverHarnessModelsResult,
  EffectiveModelSelection,
  EffectiveScope,
  ManagedProviderProfile,
  HarnessModelSettings,
  ProfileConnectionTestResult,
} from "../../../src/api/endpoints/harness.ts";
import type { EngineModels, ModelInfo } from "../../../src/api/types.ts";
import { err, type MockResponse } from "../types.ts";
import {
  asNonEmptyString,
  discoverPresetModels,
  inheritanceChain,
  isLoopbackUrl,
  isProfileUsable,
  isRecord,
  parseAllowedModels,
  parseAuthMode,
  parseExtraHeaders,
  parseProtocol,
  parseUrlMode,
  resolveEndpointUrls,
  resolveScopeFromParams,
  scopeKey,
  validateEndpointUrl,
} from "./helpers.ts";

interface ScopeSelection {
  profile_id: string;
  model_override: string | null;
}

interface HarnessMockDeps {
  now(): string;
  onCatalogChanged?(models: EngineModels): void;
}

function proof(profile: ManagedProviderProfile, id: string) {
  if (id === profile.model_id) return profile;
  const entry = profile.model_evidence?.[id];
  const verification = profile.credential_revoked ? "restricted" : entry?.verification ?? "configured";
  return {
    verification,
    tools_permitted: verification === "tools_verified" && entry?.capabilities.observed_tools === true,
    capabilities: entry?.capabilities ?? { ...profile.capabilities, observed_tools: null, observed_streaming: null },
  };
}

/** Deterministic stateful mock matching PR 1A's `/api/harness/*` wire contract. */
export function createHarnessMock(deps: HarnessMockDeps) {
  const profiles = new Map<string, ManagedProviderProfile>();
  const selections = new Map<string, ScopeSelection>();

  function syncCatalog(): void {
    if (!deps.onCatalogChanged) return;
    const globalSel = selections.get("global");
    const models: ModelInfo[] = [];
    let hasDefault = false;
    for (const profile of profiles.values()) {
      if (!isProfileUsable(profile)) continue;
      const listed = profile.allowed_models.length > 0 ? profile.allowed_models : [profile.model_id];
      for (const modelId of listed) {
        const tools = proof(profile, modelId).tools_permitted;
        const isDefault = globalSel
          ? globalSel.profile_id === profile.profile_id && (globalSel.model_override ?? profile.model_id) === modelId
          : !hasDefault && modelId === profile.model_id;
        if (isDefault) hasDefault = true;
        models.push({
          id: `${profile.profile_id}:${modelId}`,
          label: `${profile.name} · ${modelId}`,
          description: tools
            ? `${profile.name} (coding tools verified)`
            : `${profile.name} (text-only — verify coding tools)`,
          is_default: isDefault,
          custom: false,
          options: [],
          supports_tools: tools,
        });
      }
    }
    if (models.length > 0 && !hasDefault) {
      models[0]!.is_default = true;
    }
    deps.onCatalogChanged({
      engine: "orbyn-harness",
      source: models.length > 0 ? "engine" : "none",
      models,
      favorites: [],
      error: null,
      checked_at: deps.now(),
    });
  }

  function reset(): void {
    profiles.clear();
    selections.clear();
    syncCatalog();
  }

  function resolveEffective(scope: EffectiveScope): EffectiveModelSelection | null {
    for (const candidate of inheritanceChain(scope)) {
      const saved = selections.get(scopeKey(candidate));
      if (!saved) continue;
      const profile = profiles.get(saved.profile_id);
      if (!profile) continue;
      const evidence = proof(profile, saved.model_override ?? profile.model_id);
      return {
        source_scope: candidate,
        profile_id: profile.profile_id,
        profile_name: profile.name,
        protocol: profile.protocol,
        normalized_route: profile.normalized_route,
        model_id: saved.model_override ?? profile.model_id,
        revision: profile.revision,
        verification: evidence.verification,
        tools_permitted: evidence.tools_permitted,
        capabilities: structuredClone(evidence.capabilities),
      };
    }
    return null;
  }

  function handleUpsert(body: unknown): MockResponse {
    if (!isRecord(body)) return err(400, "invalid_input", "Expected a profile object.");
    const profileId = asNonEmptyString(body.profile_id);
    const name = asNonEmptyString(body.name);
    const protocol = parseProtocol(body.protocol);
    const urlMode = parseUrlMode(body.url_mode);
    const endpointUrl = asNonEmptyString(body.endpoint_url);
    const authMode = parseAuthMode(body.auth_mode);
    const modelId = asNonEmptyString(body.model_id);
    const explicitLocalTrust = Boolean(body.explicit_local_trust);

    if (!profileId) return err(400, "invalid_input", "profile_id is required.");
    if (!name) return err(400, "invalid_input", "Enter a profile name.");
    if (!protocol) return err(400, "invalid_input", "Unsupported protocol.");
    if (!endpointUrl) return err(400, "invalid_endpoint", "Enter an endpoint URL.");
    if (!authMode) return err(400, "invalid_input", "Unsupported authentication mode.");
    if (!modelId) return err(400, "invalid_input", "Enter a model ID.");

    const urlError = validateEndpointUrl(endpointUrl, explicitLocalTrust, authMode);
    if (urlError) return err(400, "invalid_endpoint", urlError);

    for (const existing of profiles.values()) {
      if (existing.profile_id !== profileId && existing.name.toLowerCase() === name.toLowerCase()) {
        return err(409, "duplicate_name", `Harness profile name '${name}' is already used by profile '${existing.profile_id}'.`);
      }
    }

    const prev = profiles.get(profileId) ?? null;
    if (body.expected_revision !== undefined && body.expected_revision !== (prev?.revision ?? 0)) {
      return err(409, "rebind_required", "Review the current provider.");
    }
    const { normalizedRoute } = resolveEndpointUrls(protocol, urlMode, endpointUrl);
    const loopback = isLoopbackUrl(endpointUrl);
    const extraHeaders = parseExtraHeaders(body.extra_headers);
    const allowedModels = parseAllowedModels(body.allowed_models, modelId);
    const maxContext = typeof body.max_context_tokens === "number" && Number.isFinite(body.max_context_tokens) && body.max_context_tokens > 0
      ? Math.round(body.max_context_tokens)
      : body.clear_context_limit === true
        ? null
        : prev?.capabilities.max_context_tokens ?? null;

    const endpointChanged = prev !== null && (
      prev.normalized_route !== normalizedRoute ||
      prev.protocol !== protocol ||
      prev.url_mode !== urlMode ||
      prev.auth_mode !== authMode ||
      prev.explicit_local_trust !== explicitLocalTrust
    );

    const apiKey = asNonEmptyString(body.api_key);
    const explicitCredRef = asNonEmptyString(body.credential_ref);
    let hasCredential = prev?.has_credential === true;
    let credentialRevoked = prev?.credential_revoked === true;
    let credentialRef: string | null = explicitCredRef ?? prev?.credential_ref ?? null;

    if (authMode === "none_local_trusted") {
      hasCredential = false;
      credentialRevoked = false;
      credentialRef = null;
    } else if (apiKey) {
      hasCredential = true;
      credentialRevoked = false;
      credentialRef = explicitCredRef ?? `harness:${profileId}/API_KEY`;
    } else if (endpointChanged) {
      hasCredential = false;
      credentialRevoked = false;
      credentialRef = explicitCredRef ?? `harness:${profileId}/API_KEY`;
    } else if (!prev) {
      hasCredential = Boolean(explicitCredRef && explicitCredRef.includes("/"));
      credentialRevoked = false;
      credentialRef = explicitCredRef ?? `harness:${profileId}/API_KEY`;
    }

    const patch = body.model_settings as Record<string, HarnessModelSettings> | undefined;
    const inherit = !endpointChanged && (!patch || Object.keys(patch).length > 0);
    const settings = Object.fromEntries(Object.entries({
      ...(inherit ? prev?.model_settings : {}), ...patch,
    }).filter(([id, entry]) => allowedModels.includes(id) && Object.keys(entry).length > 0));
    const reset = !prev || endpointChanged || apiKey !== null || prev.model_id !== modelId ||
      JSON.stringify(prev.extra_headers) !== JSON.stringify(extraHeaders);
    const unchanged = (id: string) => JSON.stringify(prev?.model_settings?.[id]) === JSON.stringify(settings[id]);
    const resetVerification = reset || !unchanged(modelId);
    const next: ManagedProviderProfile = {
      profile_id: profileId,
      probe_generation: prev?.probe_generation ?? "",
      name,
      protocol,
      url_mode: urlMode,
      endpoint_url: endpointUrl,
      normalized_route: normalizedRoute,
      is_local_loopback: loopback,
      explicit_local_trust: explicitLocalTrust,
      auth_mode: authMode,
      credential_ref: credentialRef,
      credential_revoked: credentialRevoked,
      has_credential: hasCredential,
      credential_status: credentialRevoked ? "revoked" : hasCredential ? "available" : endpointChanged ? "binding_mismatch" : "missing",
      legacy_key_possible: prev?.legacy_key_possible,
      model_id: modelId,
      allowed_models: allowedModels,
      model_settings: settings,
      model_evidence: reset ? {} : Object.fromEntries(Object.entries(prev.model_evidence ?? {})
        .filter(([id]) => allowedModels.includes(id) && unchanged(id))),
      extra_headers: extraHeaders,
      verification: resetVerification ? "configured" : prev.verification,
      capabilities: resetVerification
        ? {
            declared_tools: true,
            observed_tools: null,
            declared_streaming: true,
            observed_streaming: null,
            max_context_tokens: maxContext,
            version: (prev?.capabilities.version ?? 0) + 1,
          }
        : { ...prev.capabilities, max_context_tokens: maxContext },
      endpoint_capabilities: resetVerification
        ? { streaming: "unverified", tools: "unverified", model_listing: "unverified" }
        : structuredClone(prev.endpoint_capabilities),
      tools_permitted: resetVerification ? false : prev.tools_permitted,
      revision: prev ? (endpointChanged || apiKey ? prev.revision + 1 : prev.revision) : 1,
    };

    profiles.set(profileId, next);
    syncCatalog();
    return { status: 200, body: structuredClone(next) };
  }

  function handleSetSecret(id: string, body: unknown): MockResponse {
    const prev = profiles.get(id);
    if (!prev) return err(404, "not_found", `Harness profile '${id}' not found.`);
    if (prev.auth_mode === "none_local_trusted") {
      return err(400, "invalid_input", "Local no-key profiles do not store API keys.");
    }
    if (!isRecord(body)) return err(400, "invalid_input", "Expected { api_key }.");
    const apiKey = asNonEmptyString(body.api_key);
    if (body.expected_revision !== undefined && body.expected_revision !== prev.revision) {
      return err(409, "rebind_required", "Review the current provider.");
    }
    if (body.action !== undefined) {
      if (body.expected_revision !== prev.revision || apiKey) return err(409, "conflict", "Review the current provider.");
      if (body.action === "remove_legacy" && prev.legacy_key_possible && prev.credential_status === "available") {
        const updated = { ...prev, legacy_key_possible: false };
        profiles.set(id, updated);
        return { status: 200, body: structuredClone(updated) };
      }
      if (body.action !== "import_legacy" || prev.credential_status !== "legacy") {
        return err(409, "conflict", "No matching Keychain copy.");
      }
    } else if (!apiKey) return err(400, "invalid_input", "Enter an API key.");

    const updated: ManagedProviderProfile = {
      ...prev,
      revision: prev.revision + 1,
      credential_ref: prev.credential_ref ?? `harness:${id}/API_KEY`,
      credential_revoked: false,
      has_credential: true,
      credential_status: "available",
      verification: "configured",
      tools_permitted: false,
      model_evidence: {},
      capabilities: { ...prev.capabilities, observed_tools: null, observed_streaming: null, version: prev.capabilities.version + 1 },
      endpoint_capabilities: { streaming: "unverified", tools: "unverified", model_listing: "unverified" },
    };
    profiles.set(id, updated);
    syncCatalog();
    return { status: 200, body: structuredClone(updated) };
  }

  function handleRevoke(id: string): MockResponse {
    const prev = profiles.get(id);
    if (!prev) return err(404, "not_found", `Harness profile '${id}' not found.`);
    const updated: ManagedProviderProfile = {
      ...prev,
      credential_revoked: true,
      has_credential: false,
      credential_status: "revoked",
      verification: "restricted",
      model_evidence: {},
      tools_permitted: false,
      capabilities: { ...prev.capabilities, observed_tools: false },
      endpoint_capabilities: { ...prev.endpoint_capabilities, tools: "unsupported" },
    };
    profiles.set(id, updated);
    syncCatalog();
    return { status: 200, body: structuredClone(updated) };
  }

  function handleDelete(id: string): MockResponse {
    if (!profiles.has(id)) return err(404, "not_found", `Harness profile '${id}' not found.`);
    profiles.delete(id);
    for (const [key, sel] of selections.entries()) {
      if (sel.profile_id === id) selections.delete(key);
    }
    syncCatalog();
    return { status: 204 };
  }

  function handleTest(id: string, body: unknown): MockResponse {
    const prev = profiles.get(id);
    if (!prev) return err(404, "not_found", `Harness profile '${id}' not found.`);
    const opts = isRecord(body) ? body : {};
    const { modelsProbeUrl: probeUrl } = resolveEndpointUrls(prev.protocol, prev.url_mode, prev.endpoint_url);
    const expected = opts.expected;
    if (expected !== undefined && (!isRecord(expected) || expected.revision !== prev.revision ||
      expected.probe_generation !== (prev.probe_generation ?? "") || expected.capability_version !== prev.capabilities.version)) {
      return err(400, "invalid_input", "Connection changed. Refresh and test again.");
    }
    const model = opts.model_id === undefined ? prev.model_id : opts.model_id;
    if (typeof model !== "string" || (model !== prev.model_id && !prev.allowed_models.includes(model))) {
      return err(400, "invalid_input", "Model is not enabled.");
    }
    const prior = proof(prev, model);
    const cancelled = opts.cancel === true;
    if (cancelled || !isProfileUsable(prev)) {
      const failed: ProfileConnectionTestResult = {
        model_id: model,
        profile: structuredClone(prev),
        status: cancelled ? "cancelled" : "failed",
        error: cancelled ? "Connection probe cancelled." : prev.credential_revoked
          ? "credential has been revoked" : "No API key is saved for this profile. Save an API key before testing.",
        final_request_url: prev.normalized_route,
        models_probe_url: prev.credential_revoked ? null : probeUrl,
        metered_tokens_sent: false,
        discovered_models: [],
        manual_model_fallback: !cancelled,
        verification: prior.verification,
        capabilities: structuredClone(prior.capabilities),
      };
      return { status: 200, body: failed };
    }

    const allowTool = Boolean(opts.allow_metered_tool_probe);
    const allowText = Boolean(opts.allow_metered_text_probe);
    const discovered = discoverPresetModels(prev.endpoint_url, prev.protocol, prev.auth_mode);
    let nextVerification = prior.verification;
    let toolsPermitted = prior.tools_permitted;
    const nextCaps = { ...prior.capabilities, version: prev.capabilities.version + 1 };
    const nextEndpointCaps = { ...prev.endpoint_capabilities, model_listing: "verified" as const };

    if (allowTool) {
      nextVerification = "tools_verified";
      toolsPermitted = true;
      nextCaps.declared_tools = true;
      nextCaps.observed_tools = true;
      nextCaps.declared_streaming = true;
      nextCaps.observed_streaming = true;
      nextEndpointCaps.streaming = "verified";
      nextEndpointCaps.tools = "verified";
    } else if (allowText) {
      if (nextVerification !== "tools_verified") nextVerification = "text_verified";
      nextCaps.declared_streaming = true;
      nextCaps.observed_streaming = true;
      nextEndpointCaps.streaming = "verified";
    } else if (nextVerification === "configured") {
      nextVerification = "reachable";
    }

    const updated: ManagedProviderProfile = {
      ...prev,
      ...(model === prev.model_id
        ? { verification: nextVerification, tools_permitted: toolsPermitted, capabilities: nextCaps, endpoint_capabilities: nextEndpointCaps }
        : { capabilities: { ...prev.capabilities, version: nextCaps.version } }),
      model_evidence: {
        ...prev.model_evidence,
        [model]: { revision: prev.revision, tested_at_ms: Date.parse(deps.now()), verification: nextVerification, capabilities: nextCaps },
      },
    };
    profiles.set(id, updated);
    syncCatalog();

    const result: ProfileConnectionTestResult = {
      profile: structuredClone(updated),
      model_id: model,
      status: nextVerification,
      error: null,
      final_request_url: updated.normalized_route,
      models_probe_url: probeUrl,
      metered_tokens_sent: allowTool || allowText,
      discovered_models: discovered,
      manual_model_fallback: discovered.length === 0,
      verification: nextVerification,
      capabilities: structuredClone(nextCaps),
    };
    return { status: 200, body: result };
  }

  function handleDiscoverModels(body: unknown): MockResponse {
    if (!isRecord(body)) return err(400, "invalid_input", "Expected a discovery request object.");
    const protocol = parseProtocol(body.protocol);
    const urlMode = parseUrlMode(body.url_mode);
    const endpointUrl = asNonEmptyString(body.endpoint_url);
    const authMode = parseAuthMode(body.auth_mode);
    const explicitLocalTrust = Boolean(body.explicit_local_trust);
    if (!protocol) return err(400, "invalid_input", "Unsupported protocol.");
    if (!endpointUrl) return err(400, "invalid_endpoint", "Enter an endpoint URL first.");
    if (!authMode) return err(400, "invalid_input", "Unsupported authentication mode.");

    const urlError = validateEndpointUrl(endpointUrl, explicitLocalTrust, authMode);
    if (urlError) return err(400, "invalid_endpoint", urlError);

    const { modelsProbeUrl: probeUrl } = resolveEndpointUrls(protocol, urlMode, endpointUrl);
    if (!probeUrl) {
      const unsupported: DiscoverHarnessModelsResult = {
        discovered_models: [],
        models_probe_url: null,
        error: "Model listing is unavailable in full-route mode. Enter a model ID manually.",
      };
      return { status: 200, body: unsupported };
    }
    const apiKey = asNonEmptyString(body.api_key);
    const profileId = asNonEmptyString(body.profile_id);
    const credentialRef = asNonEmptyString(body.credential_ref);
    const savedProfile = profileId ? profiles.get(profileId) : undefined;
    const hasKey = authMode === "none_local_trusted"
      || Boolean(apiKey)
      || Boolean(savedProfile && savedProfile.has_credential === true && !savedProfile.credential_revoked)
      || Boolean(credentialRef && credentialRef.includes("/"));

    if (!hasKey) {
      const noKey: DiscoverHarnessModelsResult = {
        discovered_models: [],
        models_probe_url: probeUrl,
        error: "Enter an API key first to fetch models from this provider.",
      };
      return { status: 200, body: noKey };
    }

    const result: DiscoverHarnessModelsResult = {
      discovered_models: discoverPresetModels(endpointUrl, protocol, authMode),
      models_probe_url: probeUrl,
      error: null,
    };
    return { status: 200, body: result };
  }

  function handle(method: string, path: string, query: URLSearchParams, body: unknown): MockResponse | null {
    const seg = path.split("/").filter(Boolean).map(decodeURIComponent);
    if (seg[0] !== "api" || seg[1] !== "harness") return null;

    if (seg[2] === "profiles") {
      if (seg.length === 3) {
        if (method === "GET") return { status: 200, body: { local_credential_store: true, profiles: [...profiles.values()].map((p) => structuredClone(p)) } };
        if (method === "POST") return handleUpsert(body);
      }
      const id = seg[3];
      if (!id) return null;
      const expected = query.get("expected_revision");
      if (expected !== null && expected !== String(profiles.get(id)?.revision)) {
        return err(409, "rebind_required", "Review the current provider.");
      }
      if (seg.length === 4 && method === "DELETE") return handleDelete(id);
      if (seg.length === 5 && seg[4] === "secret" && method === "PUT") return handleSetSecret(id, body);
      if (seg.length === 5 && seg[4] === "revoke" && method === "POST") return handleRevoke(id);
      if (seg.length === 5 && seg[4] === "test" && method === "POST") return handleTest(id, body);
      return null;
    }

    if (seg[2] === "discover-models" && seg.length === 3 && method === "POST") {
      return handleDiscoverModels(body);
    }

    if (seg[2] === "effective-model" && seg.length === 3) {
      if (method === "GET") {
        const resolved = resolveScopeFromParams({
          project_id: query.get("project_id"),
          schedule_id: query.get("schedule_id"),
          worker_preset: query.get("worker_preset"),
        });
        if (!resolved.ok) return resolved.response;
        return { status: 200, body: { scope: resolved.scope, effective: resolveEffective(resolved.scope) } };
      }
      if (method === "PUT") {
        if (!isRecord(body)) return err(400, "invalid_input", "Expected a scope selection payload.");
        const resolved = resolveScopeFromParams({
          project_id: typeof body.project_id === "string" ? body.project_id : null,
          schedule_id: typeof body.schedule_id === "string" ? body.schedule_id : null,
          worker_preset: typeof body.worker_preset === "string" ? body.worker_preset : null,
        });
        if (!resolved.ok) return resolved.response;
        const key = scopeKey(resolved.scope);
        const profileId = asNonEmptyString(body.profile_id);
        const modelOverride = asNonEmptyString(body.model_override);
        if (!profileId) {
          if (modelOverride) {
            return err(400, "invalid_input", "model_override requires profile_id.");
          }
          selections.delete(key);
        } else {
          if (!profiles.has(profileId)) return err(404, "not_found", `Harness profile '${profileId}' not found.`);
          selections.set(key, { profile_id: profileId, model_override: modelOverride });
        }
        syncCatalog();
        return { status: 200, body: { scope: resolved.scope, effective: resolveEffective(resolved.scope) } };
      }
    }

    return null;
  }

  return { reset, handle };
}
