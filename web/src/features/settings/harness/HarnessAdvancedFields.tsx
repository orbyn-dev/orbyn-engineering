import { Plus, Trash2 } from "lucide-react";
import type { AuthMode, EndpointUrlMode, ProviderProtocol } from "../../../api/endpoints/harness";
import { DisclosureRow, NativeButton, NativeSelect, ToggleSwitch } from "../../../ui/native";
import { AUTH_MODE_LABELS, PROTOCOL_LABELS, URL_MODE_LABELS } from "./harnessPresets";

export interface HeaderPair {
  id: string;
  key: string;
  value: string;
}

export interface HarnessAdvancedFieldsProps {
  idPrefix: string;
  protocol: ProviderProtocol;
  urlMode: EndpointUrlMode;
  authMode: AuthMode;
  maxContextTokens: string;
  credentialRef: string;
  explicitLocalTrust: boolean;
  extraHeaders: readonly HeaderPair[];
  needsApiKey: boolean;
  offline: boolean;
  onProtocolChange(next: ProviderProtocol): void;
  onUrlModeChange(next: EndpointUrlMode): void;
  onAuthModeChange(next: AuthMode): void;
  onMaxContextTokensChange(next: string): void;
  onCredentialRefChange(next: string): void;
  onExplicitLocalTrustChange(next: boolean): void;
  onAddHeader(): void;
  onUpdateHeader(id: string, patch: Partial<Pick<HeaderPair, "key" | "value">>): void;
  onRemoveHeader(id: string): void;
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

export function HarnessAdvancedFields({
  idPrefix,
  protocol,
  urlMode,
  authMode,
  maxContextTokens,
  credentialRef,
  explicitLocalTrust,
  extraHeaders,
  needsApiKey,
  offline,
  onProtocolChange,
  onUrlModeChange,
  onAuthModeChange,
  onMaxContextTokensChange,
  onCredentialRefChange,
  onExplicitLocalTrustChange,
  onAddHeader,
  onUpdateHeader,
  onRemoveHeader,
}: HarnessAdvancedFieldsProps) {
  return (
    <DisclosureRow title="Advanced" className="oh-advanced">
      <div className="oh-form-grid">
        <div className="oh-field">
          <label className="oh-field-label" htmlFor={`${idPrefix}-protocol`}>Protocol</label>
          <NativeSelect
            id={`${idPrefix}-protocol`}
            ariaLabel="Protocol"
            options={PROTOCOL_OPTIONS}
            value={protocol}
            disabled={offline}
            onChange={(next) => onProtocolChange(next as ProviderProtocol)}
          />
        </div>

        <div className="oh-field">
          <label className="oh-field-label" htmlFor={`${idPrefix}-url-mode`}>URL mode</label>
          <NativeSelect
            id={`${idPrefix}-url-mode`}
            ariaLabel="URL mode"
            options={URL_MODE_OPTIONS}
            value={urlMode}
            disabled={offline}
            onChange={(next) => onUrlModeChange(next as EndpointUrlMode)}
          />
        </div>

        <div className="oh-field">
          <label className="oh-field-label" htmlFor={`${idPrefix}-auth`}>Authentication</label>
          <NativeSelect
            id={`${idPrefix}-auth`}
            ariaLabel="Authentication"
            options={AUTH_MODE_OPTIONS}
            value={authMode}
            disabled={offline}
            onChange={(next) => onAuthModeChange(next as AuthMode)}
          />
        </div>

        <div className="oh-field">
          <label className="oh-field-label" htmlFor={`${idPrefix}-max-ctx`}>Max context window (tokens)</label>
          <input
            id={`${idPrefix}-max-ctx`}
            className="oh-input oh-input-mono"
            type="number"
            min="1"
            step="1"
            value={maxContextTokens}
            disabled={offline}
            placeholder="Auto / provider default"
            onChange={(event) => onMaxContextTokensChange(event.target.value)}
          />
        </div>

        {needsApiKey ? (
          <div className="oh-field oh-field-full">
            <label className="oh-field-label" htmlFor={`${idPrefix}-cred-ref`}>
              External credential reference (optional)
            </label>
            <input
              id={`${idPrefix}-cred-ref`}
              className="oh-input oh-input-mono"
              type="text"
              value={credentialRef}
              disabled={offline}
              autoComplete="off"
              placeholder="e.g. vault-prod/API_KEY (leave blank for managed OS Keychain)"
              onChange={(event) => onCredentialRefChange(event.target.value)}
            />
          </div>
        ) : null}

        <div className="oh-field oh-field-full">
          <ToggleSwitch
            id={`${idPrefix}-local-trust`}
            checked={explicitLocalTrust}
            disabled={offline}
            onChange={onExplicitLocalTrustChange}
            label="Explicit local loopback trust"
            description="Allow unencrypted http:// and no-key access strictly on 127.0.0.1, localhost, or ::1."
          />
        </div>

        <div className="oh-field oh-field-full">
          <div className="oh-headers-head">
            <span className="oh-field-label">Custom HTTP headers</span>
            <NativeButton
              size="sm"
              variant="ghost"
              type="button"
              disabled={offline}
              icon={<Plus size={13} aria-hidden />}
              onClick={onAddHeader}
            >
              Add header
            </NativeButton>
          </div>
          {extraHeaders.length === 0 ? (
            <p className="oh-field-hint">No custom headers configured.</p>
          ) : (
            <div className="oh-headers-list">
              {extraHeaders.map((pair, idx) => (
                <div key={pair.id} className="oh-header-row">
                  <input
                    className="oh-input oh-input-mono"
                    type="text"
                    aria-label={`Header name ${idx + 1}`}
                    placeholder="Header name"
                    value={pair.key}
                    disabled={offline}
                    onChange={(event) => onUpdateHeader(pair.id, { key: event.target.value })}
                  />
                  <input
                    className="oh-input oh-input-mono"
                    type="text"
                    aria-label={`Header value ${idx + 1}`}
                    placeholder="Value"
                    value={pair.value}
                    disabled={offline}
                    onChange={(event) => onUpdateHeader(pair.id, { value: event.target.value })}
                  />
                  <button
                    type="button"
                    className="oh-icon-btn"
                    aria-label={`Remove header ${idx + 1}`}
                    disabled={offline}
                    onClick={() => onRemoveHeader(pair.id)}
                  >
                    <Trash2 size={14} aria-hidden />
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </DisclosureRow>
  );
}
