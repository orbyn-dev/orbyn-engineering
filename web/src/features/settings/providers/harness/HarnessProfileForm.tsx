import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import type {
  AuthMode,
  EndpointUrlMode,
  ManagedProviderProfile,
  ProviderProtocol,
  UpsertProfileSpec,
} from "../../../../api/endpoints/harness";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../../../ui/native";
import {
  AUTH_MODE_LABELS,
  HARNESS_PRESETS,
  PROTOCOL_LABELS,
  URL_MODE_LABELS,
  formatHarnessError,
  uniqueProfileId,
  type HarnessPreset,
} from "./harnessPresets";

export interface HarnessProfileFormProps {
  initial?: ManagedProviderProfile | null;
  existingProfileIds?: readonly string[];
  saving?: boolean;
  offline?: boolean;
  onSubmit(spec: UpsertProfileSpec): Promise<void>;
  onCancel(): void;
}

const PROTOCOL_OPTIONS = (Object.entries(PROTOCOL_LABELS) as [ProviderProtocol, string][]).map(
  ([value, label]) => ({ value, label }),
);
const URL_MODE_OPTIONS = (Object.entries(URL_MODE_LABELS) as [EndpointUrlMode, string][]).map(
  ([value, label]) => ({ value, label }),
);
const AUTH_MODE_OPTIONS = (Object.entries(AUTH_MODE_LABELS) as [AuthMode, string][]).map(
  ([value, label]) => ({ value, label }),
);

export function HarnessProfileForm({
  initial = null,
  existingProfileIds = [],
  saving = false,
  offline = false,
  onSubmit,
  onCancel,
}: HarnessProfileFormProps) {
  const idPrefix = useId();
  const isEditing = initial !== null;
  const nameInputRef = useRef<HTMLInputElement | null>(null);

  const [name, setName] = useState(initial?.name ?? "");
  const [protocol, setProtocol] = useState<ProviderProtocol>(initial?.protocol ?? "open_ai_chat_completions");
  const [urlMode, setUrlMode] = useState<EndpointUrlMode>(initial?.url_mode ?? "base_url");
  const [endpointUrl, setEndpointUrl] = useState(initial?.endpoint_url ?? "");
  const [authMode, setAuthMode] = useState<AuthMode>(initial?.auth_mode ?? "bearer_key");
  const [credentialRef, setCredentialRef] = useState(initial?.credential_ref ?? "");
  const [modelId, setModelId] = useState(initial?.model_id ?? "");
  const [explicitLocalTrust, setExplicitLocalTrust] = useState(initial?.explicit_local_trust ?? false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    nameInputRef.current?.focus();
  }, []);

  const applyPreset = (preset: HarnessPreset) => {
    setName(preset.name);
    setProtocol(preset.protocol);
    setUrlMode(preset.url_mode);
    setEndpointUrl(preset.endpoint_url);
    setAuthMode(preset.auth_mode);
    setCredentialRef(preset.credential_ref);
    setModelId(preset.model_id);
    setExplicitLocalTrust(preset.explicit_local_trust);
    setError(null);
  };

  const needsCredentialRef = authMode !== "none_local_trusted";
  const nextCredRef = needsCredentialRef ? credentialRef.trim() : null;
  const revisionInputsChanged =
    isEditing &&
    (endpointUrl.trim() !== initial.endpoint_url ||
      protocol !== initial.protocol ||
      urlMode !== initial.url_mode ||
      authMode !== initial.auth_mode ||
      explicitLocalTrust !== initial.explicit_local_trust ||
      nextCredRef !== initial.credential_ref ||
      modelId.trim() !== initial.model_id);

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setError(null);
    const trimmedName = name.trim();
    const trimmedUrl = endpointUrl.trim();
    const trimmedModel = modelId.trim();
    const trimmedCredRef = credentialRef.trim();

    if (!trimmedName) return setError("Enter a profile name.");
    if (!trimmedUrl) return setError("Enter an endpoint URL.");
    if (!trimmedModel) return setError("Enter a model ID (manual model IDs are always supported).");
    if (needsCredentialRef && !trimmedCredRef) {
      return setError("Enter a credential reference name for this authentication mode.");
    }

    const spec: UpsertProfileSpec = {
      profile_id: initial ? initial.profile_id : uniqueProfileId(trimmedName, existingProfileIds),
      name: trimmedName,
      protocol,
      url_mode: urlMode,
      endpoint_url: trimmedUrl,
      auth_mode: authMode,
      credential_ref: needsCredentialRef ? trimmedCredRef : null,
      model_id: trimmedModel,
      explicit_local_trust: explicitLocalTrust,
      ...(initial
        ? {
            extra_headers: initial.extra_headers,
            max_context_tokens: initial.capabilities.max_context_tokens,
          }
        : {}),
    };

    try {
      await onSubmit(spec);
    } catch (failure) {
      setError(formatHarnessError(failure));
    }
  };

  return (
    <form
      className="harness-form"
      aria-label={isEditing ? `Edit harness profile ${initial.name}` : "Add harness profile"}
      onSubmit={(event) => void handleSubmit(event)}
      noValidate
    >
      <h4 className="harness-form-title">
        {isEditing ? `Edit connection: ${initial.name}` : "Add direct harness connection"}
      </h4>

      {!isEditing ? (
        <div className="harness-field">
          <span className="harness-field-label">Quick-fill preset</span>
          <div className="harness-presets" role="group" aria-label="Connection presets">
            {HARNESS_PRESETS.map((preset) => (
              <NativeButton key={preset.id} size="sm" type="button" onClick={() => applyPreset(preset)}>
                {preset.label}
              </NativeButton>
            ))}
          </div>
        </div>
      ) : null}

      {isEditing ? (
        <div className="harness-warning-banner" role="note">
          <strong>Session pinning:</strong>{" "}
          {revisionInputsChanged
            ? "Changing this profile's endpoint, protocol, authentication, trust, credential reference, or model bumps its revision and resets verification. Existing sessions stay pinned to the previous revision and require an explicit rebind—never silently redirected."
            : "Existing sessions stay pinned to their admitted profile revision. Endpoint or model edits require an explicit rebind before existing sessions use the new target."}
        </div>
      ) : null}

      {error ? <p className="field-error" role="alert">{error}</p> : null}

      <div className="harness-form-grid">
        <div className="harness-field">
          <label className="harness-field-label" htmlFor={`${idPrefix}-name`}>Profile name</label>
          <input
            ref={nameInputRef}
            id={`${idPrefix}-name`}
            className="harness-input"
            type="text"
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder="e.g. OpenAI Production"
            required
          />
        </div>

        <div className="harness-field">
          <label className="harness-field-label" htmlFor={`${idPrefix}-model`}>Model ID</label>
          <input
            id={`${idPrefix}-model`}
            className="harness-input harness-input-mono"
            type="text"
            value={modelId}
            onChange={(event) => setModelId(event.target.value)}
            placeholder="e.g. gpt-4.1 or deepseek-chat"
            required
          />
          <p className="harness-field-hint">
            Manual model ID entry is always supported even when endpoint discovery is unavailable.
          </p>
        </div>

        <div className="harness-field">
          <label className="harness-field-label" htmlFor={`${idPrefix}-protocol`}>Protocol</label>
          <NativeSelect
            id={`${idPrefix}-protocol`}
            ariaLabel="Protocol"
            options={PROTOCOL_OPTIONS}
            value={protocol}
            onChange={(next) => setProtocol(next as ProviderProtocol)}
          />
        </div>

        <div className="harness-field">
          <label className="harness-field-label" htmlFor={`${idPrefix}-url-mode`}>URL mode</label>
          <NativeSelect
            id={`${idPrefix}-url-mode`}
            ariaLabel="URL mode"
            options={URL_MODE_OPTIONS}
            value={urlMode}
            onChange={(next) => setUrlMode(next as EndpointUrlMode)}
          />
        </div>

        <div className="harness-field harness-field-full">
          <label className="harness-field-label" htmlFor={`${idPrefix}-endpoint`}>Endpoint URL</label>
          <input
            id={`${idPrefix}-endpoint`}
            className="harness-input harness-input-mono"
            type="url"
            value={endpointUrl}
            onChange={(event) => setEndpointUrl(event.target.value)}
            placeholder={urlMode === "full_route" ? "https://api.openai.com/v1/chat/completions" : "https://api.openai.com/v1"}
            required
          />
        </div>

        <div className="harness-field">
          <label className="harness-field-label" htmlFor={`${idPrefix}-auth`}>Authentication mode</label>
          <NativeSelect
            id={`${idPrefix}-auth`}
            ariaLabel="Authentication mode"
            options={AUTH_MODE_OPTIONS}
            value={authMode}
            onChange={(next) => {
              const mode = next as AuthMode;
              setAuthMode(mode);
              if (mode === "none_local_trusted") setExplicitLocalTrust(true);
            }}
          />
        </div>

        {needsCredentialRef ? (
          <div className="harness-field">
            <label className="harness-field-label" htmlFor={`${idPrefix}-cred-ref`}>Credential reference</label>
            <input
              id={`${idPrefix}-cred-ref`}
              className="harness-input harness-input-mono"
              type="text"
              value={credentialRef}
              onChange={(event) => setCredentialRef(event.target.value)}
              placeholder="e.g. openai-api-key"
              autoComplete="off"
              required
            />
            <p className="harness-field-hint">
              Named reference to a stored secret. Raw API keys are never echoed here.
            </p>
          </div>
        ) : null}

        <div className="harness-field harness-field-full">
          <ToggleSwitch
            id={`${idPrefix}-local-trust`}
            checked={explicitLocalTrust}
            onChange={setExplicitLocalTrust}
            label="Explicit local loopback trust"
            description="Allow unencrypted http:// and no-key authentication only on local loopback addresses (127.0.0.1, localhost, ::1)."
          />
        </div>
      </div>

      <div className="harness-form-footer">
        <NativeButton size="sm" type="button" onClick={onCancel} disabled={saving}>Cancel</NativeButton>
        <NativeButton size="sm" variant="primary" type="submit" busy={saving} disabled={offline}>
          {isEditing ? "Save changes" : "Save connection"}
        </NativeButton>
      </div>
    </form>
  );
}
