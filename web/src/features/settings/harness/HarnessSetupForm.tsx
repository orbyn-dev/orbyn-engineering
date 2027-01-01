import { ApiFailure } from "../../../api/client";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent } from "react";
import { Eye, EyeOff, KeyRound, X } from "lucide-react";
import {
  type DiscoverHarnessModelsPayload,
  type AuthMode,
  type EndpointUrlMode,
  type HarnessSecretUpdate,
  type ManagedProviderProfile,
  type ProviderProtocol,
  type UpsertProfileSpec,
} from "../../../api/endpoints/harness";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { NativeButton, StatusPill } from "../../../ui/native";
import { HarnessAdvancedFields, type HeaderPair } from "./HarnessAdvancedFields";
import { ModelDetailsEditor, applyModelEdits, type ModelEdits } from "./HarnessModelDetails";
import { useHarnessDiscovery } from "./useHarnessDiscovery";
import { HarnessKeyAction, KEY_NOTICE } from "./credentials/HarnessKeyAction";
import { HarnessModelChecklist } from "./HarnessModelChecklist";
import {
  formatHarnessError,
  getProfileModels,
  resolveHarnessProfileBrand,
  uniqueProfileId,
  type HarnessPreset,
} from "./harnessPresets";
import "./orbynHarness.css";
import "./harnessForm.css";

export interface HarnessSetupDraft {
  baseRevision?: number;
  name: string;
  protocol: ProviderProtocol;
  urlMode: EndpointUrlMode;
  endpointUrl: string;
  authMode: AuthMode;
  explicitLocalTrust: boolean;
  credentialRef: string;
  modelId: string;
  allowedModels: string[];
  detailModel: string;
  edits: ModelEdits;
  extraHeaders: HeaderPair[];
  maxContextTokens: string;
}

export interface HarnessSetupFormProps {
  localStore?: boolean;
  preset?: HarnessPreset | null;
  initial?: ManagedProviderProfile | null;
  draft?: HarnessSetupDraft;
  existingProfileIds: readonly string[];
  saving: boolean;
  isBusy?: boolean;
  offline: boolean;
  onDraftChange?(draft: HarnessSetupDraft | null): void;
  onSubmit(spec: UpsertProfileSpec): Promise<void>;
  onReplaceSecret?(profileId: string, apiKey: HarnessSecretUpdate): Promise<void>;
  onRevokeKey?(profile: ManagedProviderProfile): Promise<void>;
  onCancel(): void;
}

function pairsFromRecord(record?: Record<string, string>): HeaderPair[] {
  if (!record) return [];
  return Object.entries(record).map(([key, value], idx) => ({ id: `hdr-${idx}-${key}`, key, value }));
}

function recordFromPairs(pairs: readonly HeaderPair[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const pair of pairs) {
    const k = pair.key.trim();
    if (k) out[k] = pair.value;
  }
  return out;
}

function cleanDraftFor(
  initial: ManagedProviderProfile | null,
  preset: HarnessPreset | null,
): HarnessSetupDraft {
  return {
    baseRevision: initial?.revision,
    name: initial?.name ?? preset?.defaultName ?? "",
    protocol: initial?.protocol ?? preset?.protocol ?? "open_ai_chat_completions",
    urlMode: initial?.url_mode ?? preset?.url_mode ?? "base_url",
    endpointUrl: initial?.endpoint_url ?? preset?.endpoint_url ?? "",
    authMode: initial?.auth_mode ?? preset?.auth_mode ?? "bearer_key",
    explicitLocalTrust: initial?.explicit_local_trust ?? preset?.explicit_local_trust ?? false,
    credentialRef: initial?.credential_ref && !initial.credential_ref.startsWith("harness:") ? initial.credential_ref : "",
    modelId: initial?.model_id ?? preset?.defaultModelId ?? "",
    allowedModels: initial ? getProfileModels(initial) : preset?.defaultModelId ? [preset.defaultModelId] : [],
    detailModel: "",
    edits: new Map(),
    extraHeaders: pairsFromRecord(initial?.extra_headers),
    maxContextTokens: initial?.capabilities.max_context_tokens != null ? String(initial.capabilities.max_context_tokens) : "",
  };
}

function isDraftDirty(current: HarnessSetupDraft, baseline: HarnessSetupDraft): boolean {
  const scalars: (keyof HarnessSetupDraft)[] = [
    "name", "protocol", "urlMode", "endpointUrl", "authMode", "explicitLocalTrust",
    "credentialRef", "modelId", "maxContextTokens", "detailModel",
  ];
  return scalars.some((k) => current[k] !== baseline[k]) || current.edits.size > 0
    || current.allowedModels.length !== baseline.allowedModels.length
    || current.allowedModels.some((m, i) => m !== baseline.allowedModels[i])
    || current.extraHeaders.length !== baseline.extraHeaders.length
    || current.extraHeaders.some((r, i) => r.key !== baseline.extraHeaders[i]?.key || r.value !== baseline.extraHeaders[i]?.value);
}

export function HarnessSetupForm({
  localStore = false, preset = null, initial = null, draft, existingProfileIds,
  saving, isBusy = false, offline, onDraftChange, onSubmit, onReplaceSecret, onRevokeKey, onCancel,
}: HarnessSetupFormProps) {
  const idPrefix = useId();
  const isEditing = initial !== null;
  const focusRef = useRef<HTMLInputElement | null>(null);
  const headerSeqRef = useRef(0);
  const baseline = useMemo(() => cleanDraftFor(initial, preset), [initial, preset]);

  const [name, setName] = useState(draft?.name ?? baseline.name);
  const [protocol, setProtocol] = useState<ProviderProtocol>(draft?.protocol ?? baseline.protocol);
  const [urlMode, setUrlMode] = useState<EndpointUrlMode>(draft?.urlMode ?? baseline.urlMode);
  const [endpointUrl, setEndpointUrl] = useState(draft?.endpointUrl ?? baseline.endpointUrl);
  const [authMode, setAuthMode] = useState<AuthMode>(draft?.authMode ?? baseline.authMode);
  const [explicitLocalTrust, setExplicitLocalTrust] = useState(draft?.explicitLocalTrust ?? baseline.explicitLocalTrust);
  const [apiKey, setApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [replacingKey, setReplacingKey] = useState(false);
  const [savingSecret, setSavingSecret] = useState(false);
  const [secretNote, setSecretNote] = useState<string | null>(null);
  const [credentialRef, setCredentialRef] = useState(draft?.credentialRef ?? baseline.credentialRef);
  const [modelId, setModelId] = useState(draft?.modelId ?? baseline.modelId);
  const [allowedModels, setAllowedModels] = useState<string[]>(() => [...(draft ?? baseline).allowedModels]);
  const [detailModel, setDetailModel] = useState(draft?.detailModel ?? baseline.detailModel);
  const [edits, setEdits] = useState<ModelEdits>(() => new Map(draft?.edits));
  const enabledModels = [...new Set([modelId.trim(), ...allowedModels].filter(Boolean))];
  const [extraHeaders, setExtraHeaders] = useState<HeaderPair[]>(() => (draft ?? baseline).extraHeaders.map((pair) => ({ ...pair })));
  const [maxContextTokens, setMaxContextTokens] = useState(draft?.maxContextTokens ?? baseline.maxContextTokens);

  const [error, setError] = useState<string | null>(null);
  const onDraftChangeRef = useRef(onDraftChange);
  onDraftChangeRef.current = onDraftChange;
  const didSyncInitialDraftRef = useRef(false);
  const hadInitialDraftRef = useRef(draft !== undefined);

  useEffect(() => { focusRef.current?.focus(); }, []);
  useEffect(() => { if (replacingKey) focusRef.current?.focus(); }, [replacingKey]);

  const currentDraft = useMemo<HarnessSetupDraft>(() => ({
    baseRevision: initial?.revision, name, protocol, urlMode, endpointUrl, authMode, explicitLocalTrust,
    credentialRef, modelId, allowedModels, detailModel, edits, extraHeaders, maxContextTokens,
  }), [initial?.revision, name, protocol, urlMode, endpointUrl, authMode, explicitLocalTrust, credentialRef, modelId, allowedModels, detailModel, edits, extraHeaders, maxContextTokens]);

  useEffect(() => {
    const dirty = isDraftDirty(currentDraft, baseline);
    if (!didSyncInitialDraftRef.current) {
      didSyncInitialDraftRef.current = true;
      if (!dirty && !hadInitialDraftRef.current) return;
    }
    onDraftChangeRef.current?.(dirty ? currentDraft : null);
  }, [currentDraft, baseline]);

  const actionLocked = saving || savingSecret || isBusy;

  const needsApiKey = authMode !== "none_local_trusted";
  const hasSavedCredential = Boolean(initial && initial.has_credential === true && !initial.credential_revoked);
  const managed = !credentialRef.trim() && localStore;
  const brand = initial ? resolveHarnessProfileBrand(initial) : (preset?.brand ?? "custom");

  // Only URL/endpoint/protocol/auth/trust changes invalidate the route binding and bump revision (HARNESS-007).
  const endpointBindingChanged =
    isEditing &&
    (endpointUrl.trim() !== initial.endpoint_url ||
      protocol !== initial.protocol ||
      urlMode !== initial.url_mode ||
      authMode !== initial.auth_mode ||
      explicitLocalTrust !== initial.explicit_local_trust);

  const canImport = managed && initial?.credential_status === "legacy" && !endpointBindingChanged
    && !apiKey && !!onReplaceSecret && JSON.stringify(recordFromPairs(extraHeaders)) === JSON.stringify(initial.extra_headers);

  const savedRoute = useMemo<DiscoverHarnessModelsPayload | undefined>(() => (
    initial ? {
      protocol: initial.protocol, url_mode: initial.url_mode, endpoint_url: initial.endpoint_url,
      auth_mode: initial.auth_mode, profile_id: initial.profile_id,
      ...(baseline.credentialRef ? { credential_ref: baseline.credentialRef } : {}),
      explicit_local_trust: initial.explicit_local_trust, extra_headers: initial.extra_headers,
    } : undefined
  ), [initial, baseline.credentialRef]);

  const route = useMemo<DiscoverHarnessModelsPayload>(() => ({
    protocol,
    url_mode: urlMode,
    endpoint_url: endpointUrl.trim(),
    auth_mode: authMode,
    ...(apiKey.trim() ? { api_key: apiKey.trim() } : {}),
    ...(initial ? { profile_id: initial.profile_id } : {}),
    ...(credentialRef.trim() ? { credential_ref: credentialRef.trim() } : {}),
    explicit_local_trust: explicitLocalTrust,
    extra_headers: recordFromPairs(extraHeaders),
  }), [protocol, urlMode, endpointUrl, authMode, apiKey, initial, credentialRef, explicitLocalTrust, extraHeaders]);
  const { checklist, settingsFor, invalidateCredential } = useHarnessDiscovery(
    route, modelId, allowedModels, initial?.model_settings,
    initial ? `${initial.revision}:${initial.capabilities.version}:${initial.credential_revoked}:${initial.has_credential}` : "",
    savedRoute,
  );

  const handleReplaceSecretNow = async () => {
    if (saving || savingSecret || offline || isBusy || endpointBindingChanged) return;
    if (!initial || !onReplaceSecret || !managed) return;
    const trimmedKey = apiKey.trim();
    if (!trimmedKey) {
      setError("Enter a new API key to save.");
      return;
    }
    setSavingSecret(true);
    setError(null);
    setSecretNote(null);
    try {
      await onReplaceSecret(initial.profile_id, { api_key: trimmedKey, expected_revision: initial.revision });
      invalidateCredential();
      setApiKey("");
      setReplacingKey(false);
      setSecretNote("API key saved.");
    } catch (failure) {
      setError(formatHarnessError(failure, trimmedKey));
    } finally {
      setSavingSecret(false);
    }
  };

  const handleInlineRevoke = async () => {
    if (saving || savingSecret || offline || isBusy || !initial || !onRevokeKey) return;
    setError(null);
    setSecretNote(null);
    try {
      await onRevokeKey(initial);
      invalidateCredential();
    } catch (failure) {
      setError(formatHarnessError(failure));
    }
  };

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (saving || savingSecret || offline || isBusy) return;
    setError(null);
    const trimmedName = name.trim();
    const trimmedUrl = endpointUrl.trim();
    const trimmedModel = modelId.trim();
    const trimmedKey = apiKey.trim();
    const trimmedRef = credentialRef.trim();

    if (!trimmedName) return setError("Enter a provider name.");
    if (!trimmedUrl) return setError("Enter an endpoint URL.");
    if (!trimmedModel) return setError("Enter or select a default model ID.");
    if (trimmedRef && !trimmedRef.includes("/")) {
      return setError("External credential reference must use <instance>/<KEY> format, or leave it blank.");
    }

    if (needsApiKey && !trimmedRef && !localStore) return setError("Update the Orbyn service before saving an API key.");
    if (needsApiKey && trimmedKey && trimmedRef) return setError("Use either an API key or an external credential reference.");
    if (needsApiKey && endpointBindingChanged && !trimmedKey && !trimmedRef && hasSavedCredential) {
      return setError("Enter a new API key for this destination.");
    }

    let parsedContext: number | null | undefined;
    if (maxContextTokens.trim()) {
      const value = Number(maxContextTokens.trim());
      if (!Number.isInteger(value) || value <= 0) {
        return setError("Max context window must be a positive whole number of tokens.");
      }
      parsedContext = value;
    } else if (isEditing) {
      parsedContext = null;
    }

    let settings;
    try {
      settings = applyModelEdits(enabledModels, settingsFor(enabledModels), edits, route);
    } catch (failure) {
      return setError(formatHarnessError(failure));
    }
    const spec: UpsertProfileSpec = {
      expected_revision: initial?.revision ?? 0,
      profile_id: initial ? initial.profile_id : uniqueProfileId(trimmedName, existingProfileIds),
      name: trimmedName,
      protocol,
      url_mode: urlMode,
      endpoint_url: trimmedUrl,
      auth_mode: authMode,
      ...(needsApiKey && trimmedRef ? { credential_ref: trimmedRef } : needsApiKey ? {} : { credential_ref: null }),
      ...(needsApiKey && trimmedKey ? { api_key: trimmedKey } : {}),
      model_id: trimmedModel,
      allowed_models: enabledModels,
      model_settings: settings,
      ...(parsedContext === null && initial?.capabilities.max_context_tokens != null ? { clear_context_limit: true } : {}),
      explicit_local_trust: explicitLocalTrust,
      extra_headers: recordFromPairs(extraHeaders),
      ...(parsedContext !== undefined ? { max_context_tokens: parsedContext } : {}),
    };

    try {
      await onSubmit(spec);
    } catch (failure) {
      setError(formatHarnessError(failure, trimmedKey));
    }
  };

  const addHeaderRow = () => {
    let nextSeq = headerSeqRef.current + 1;
    const used = new Set(extraHeaders.map((row) => row.id));
    while (used.has(`hdr-new-${nextSeq}`)) nextSeq += 1;
    headerSeqRef.current = nextSeq;
    setExtraHeaders((prev) => [...prev, { id: `hdr-new-${nextSeq}`, key: "", value: "" }]);
  };

  return (
    <form
      className={isEditing ? "oh-form oh-form-inline" : "oh-form"}
      aria-label={isEditing ? `Edit ${initial.name}` : `Connect ${preset?.title ?? "API provider"}`}
      onSubmit={(event) => void handleSubmit(event)}
      noValidate
    >
      <div className="oh-form-head">
        <div className="oh-form-head-title">
          <span className="oh-logo-tile oh-logo-tile-sm" aria-hidden="true">
            <ProviderLogo provider={brand} size={16} decorative />
          </span>
          <h3 className="oh-form-title">
            {isEditing ? `Edit ${initial.name}` : `Connect ${preset?.title ?? "API provider"}`}
          </h3>
        </div>
        <button
          type="button"
          className="oh-icon-btn oh-icon-btn-sm"
          aria-label="Close form"
          disabled={actionLocked}
          onClick={onCancel}
        >
          <X size={15} aria-hidden />
        </button>
      </div>

      {endpointBindingChanged ? (
        <p className="oh-warn-note" role="note">
          Changing the endpoint URL, protocol, or authentication resets verification and bumps the profile revision.
          Existing sessions stay pinned to the previous revision until rebound.
        </p>
      ) : null}

      {error ? <p className="field-error" role="alert">{error}</p> : null}
      {secretNote ? <p className="oh-discover-note" role="status">{secretNote}</p> : null}

      <div className="oh-form-grid">
        <div className="oh-field">
          <label className="oh-field-label" htmlFor={`${idPrefix}-name`}>Provider name</label>
          <input
            ref={hasSavedCredential || !needsApiKey ? focusRef : undefined}
            id={`${idPrefix}-name`}
            className="oh-input"
            type="text"
            value={name}
            disabled={offline || actionLocked}
            placeholder="e.g. Anthropic"
            onChange={(event) => setName(event.target.value)}
            required
          />
        </div>

        <div className="oh-field">
          <label className="oh-field-label" htmlFor={`${idPrefix}-endpoint`}>Endpoint URL</label>
          <input
            id={`${idPrefix}-endpoint`}
            className="oh-input oh-input-mono"
            type="url"
            value={endpointUrl}
            disabled={offline || actionLocked}
            placeholder={urlMode === "full_route" ? "https://api.openai.com/v1/responses" : "https://api.openai.com/v1"}
            onChange={(event) => setEndpointUrl(event.target.value)}
            required
          />
        </div>

        {needsApiKey ? (
          <div className="oh-field oh-field-full">
            {hasSavedCredential && !replacingKey && !endpointBindingChanged && !apiKey ? (
              <>
                <span className="oh-field-label">API key</span>
                <div className="oh-key-saved-bar">
                  <StatusPill tone="done" label={managed ? "Key saved in this profile" : "Key saved"} />
                  <div className="oh-key-saved-actions">
                    <NativeButton
                      size="sm"
                      type="button"
                      disabled={offline || actionLocked}
                      icon={<KeyRound size={13} aria-hidden />}
                      onClick={() => {
                        setReplacingKey(true);
                        setSecretNote(null);
                      }}
                    >
                      Replace key
                    </NativeButton>
                    {initial && onRevokeKey ? (
                      <HarnessKeyAction action="revoke" profile={initial} disabled={offline || actionLocked} onConfirm={handleInlineRevoke} />
                    ) : null}
                  </div>
                </div>
              </>
            ) : (
              <>
                {initial && <code className="oh-route-code">{endpointBindingChanged ? endpointUrl : initial.normalized_route}</code>}
                <label className="oh-field-label" htmlFor={`${idPrefix}-apikey`}>API key</label>
                <div className="oh-secret-input-row">
                  <input
                    ref={!hasSavedCredential || replacingKey ? focusRef : undefined}
                    id={`${idPrefix}-apikey`}
                    className="oh-input oh-input-mono"
                    type={showKey ? "text" : "password"}
                    value={apiKey}
                    disabled={offline || actionLocked || !localStore}
                    autoComplete="off"
                    spellCheck={false}
                    placeholder={preset?.apiKeyPlaceholder || "Paste API key"}
                    onChange={(event) => setApiKey(event.target.value)}
                  />
                  <button
                    type="button"
                    className="oh-icon-btn"
                    aria-label={showKey ? "Hide API key" : "Show API key"}
                    aria-pressed={showKey}
                    disabled={actionLocked}
                    onClick={() => setShowKey((prev) => !prev)}
                  >
                    {showKey ? <EyeOff size={15} aria-hidden /> : <Eye size={15} aria-hidden />}
                  </button>
                  {isEditing && replacingKey && onReplaceSecret ? (
                    <>
                      <NativeButton
                        size="sm"
                        variant="primary"
                        type="button"
                        busy={savingSecret}
                        disabled={offline || actionLocked || !apiKey.trim() || endpointBindingChanged || !!credentialRef.trim()}
                        onClick={() => void handleReplaceSecretNow()}
                      >
                        Save key
                      </NativeButton>
                      <NativeButton
                        size="sm"
                        variant="ghost"
                        type="button"
                        disabled={actionLocked}
                        onClick={() => {
                          setReplacingKey(false);
                          setApiKey("");
                        }}
                      >
                        Keep existing
                      </NativeButton>
                    </>
                  ) : null}
                </div>
                {canImport && initial && onReplaceSecret && (
                  <HarnessKeyAction action="import_legacy" profile={initial} disabled={offline || actionLocked}
                    onConfirm={async () => {
                      try {
                        await onReplaceSecret(initial.profile_id, { action: "import_legacy", expected_revision: initial.revision });
                        invalidateCredential();
                      } catch (failure) {
                        const known = failure instanceof ApiFailure && ["keychain_access_denied", "keychain_blocked", "local_credential_store",
                          "local_credential_cleanup", "local_credential_sync", "person_required", "desktop_required", "rebind_required"].includes(failure.code);
                        throw new ApiFailure("import_failed", known ? formatHarnessError(failure) : "Couldn’t import the key. Cancel to enter it manually.", 503);
                      }
                    }} />
                )}
                {isEditing && endpointBindingChanged && <p className="oh-field-hint">Click Save changes below to bind this new key to the updated endpoint.</p>}
                <p className="oh-field-hint">{managed ? KEY_NOTICE : credentialRef.trim()
                  ? "Clear the external reference before entering an API key." : "Update the Orbyn service before saving an API key."}</p>
              </>
            )}
          </div>
        ) : null}
      </div>

      <HarnessModelChecklist
        modelId={modelId}
        allowedModels={allowedModels}
        {...checklist}
        offline={offline || actionLocked}
        onManualAdd={setDetailModel}
        onModelIdChange={setModelId}
        onAllowedModelsChange={setAllowedModels}
      />

      <ModelDetailsEditor selected={detailModel} setSelected={setDetailModel} route={route}
        ids={enabledModels} settings={settingsFor(enabledModels)} edits={edits} onChange={setEdits}
        disabled={offline || actionLocked} context={maxContextTokens} />

      <HarnessAdvancedFields
        idPrefix={idPrefix}
        protocol={protocol}
        urlMode={urlMode}
        authMode={authMode}
        maxContextTokens={maxContextTokens}
        credentialRef={credentialRef}
        explicitLocalTrust={explicitLocalTrust}
        extraHeaders={extraHeaders}
        needsApiKey={needsApiKey}
        offline={offline || actionLocked}
        onProtocolChange={setProtocol}
        onUrlModeChange={setUrlMode}
        onAuthModeChange={(mode) => {
          setAuthMode(mode);
          if (mode === "none_local_trusted") {
            setExplicitLocalTrust(true);
            setApiKey("");
            setShowKey(false);
            setReplacingKey(false);
          }
        }}
        onMaxContextTokensChange={setMaxContextTokens}
        onCredentialRefChange={setCredentialRef}
        onExplicitLocalTrustChange={setExplicitLocalTrust}
        onAddHeader={addHeaderRow}
        onUpdateHeader={(id, patch) =>
          setExtraHeaders((prev) => prev.map((row) => (row.id === id ? { ...row, ...patch } : row)))
        }
        onRemoveHeader={(id) => setExtraHeaders((prev) => prev.filter((row) => row.id !== id))}
      />

      <div className="oh-form-footer">
        {!isEditing ? (
          <p className="oh-field-hint oh-form-footer-note">
            After saving, run Verify coding tools (1 minimal tool-call ping) to enable file edits and shell commands.
          </p>
        ) : null}
        <div className="oh-form-footer-actions">
          <NativeButton size="sm" type="button" disabled={actionLocked} onClick={onCancel}>
            Cancel
          </NativeButton>
          <NativeButton size="sm" variant="primary" type="submit" busy={saving} disabled={offline || actionLocked || (needsApiKey && !credentialRef.trim() && !localStore)}>
            {isEditing ? "Save changes" : "Save provider"}
          </NativeButton>
        </div>
      </div>
    </form>
  );
}
