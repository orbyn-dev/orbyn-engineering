import { useState } from "react";
import { Button } from "../../../ui/controls";
import "./orgBilling.css";
import { Dialog } from "../../../ui/Dialog";
import type { OrgBillingConnectRequest, OrgBillingConnection, OrgBillingProviderSupport } from "../api";
import { connectErrorMessage, orgProviderLabel } from "./orgBillingFormat";

export function ConnectOrgBillingDialog({ providers, initialProvider, existing, onClose, onConnect }: {
  providers: readonly OrgBillingProviderSupport[];
  initialProvider: string;
  existing?: OrgBillingConnection;
  onClose(): void;
  onConnect(provider: string, request: OrgBillingConnectRequest): Promise<OrgBillingConnection>;
}) {
  const supported = providers.filter((entry) => entry.supported);
  const [provider, setProvider] = useState(initialProvider);
  const [key, setKey] = useState("");
  const [orgId, setOrgId] = useState(existing?.org_id ?? "");
  const [label, setLabel] = useState(existing?.label ?? "");
  const [baseUrl, setBaseUrl] = useState(existing?.base_url ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const current = providers.find((entry) => entry.provider === provider);
  const providerName = orgProviderLabel(provider);
  const title = `Connect ${providerName} organization billing`;
  const submit = async () => {
    if (busy) return;
    if (!key.trim()) {
      setError("Enter a separate Admin API key without spaces or line breaks.");
      return;
    }
    setBusy(true);
    setError(null);
    const request: OrgBillingConnectRequest = { admin_api_key: key.trim() };
    if (orgId.trim()) request.org_id = orgId.trim();
    if (label.trim()) request.label = label.trim();
    if (baseUrl.trim()) request.base_url = baseUrl.trim();
    try {
      await onConnect(provider, request);
      onClose();
    } catch (caught) {
      setError(connectErrorMessage(caught, provider, providers, request.admin_api_key));
      setBusy(false);
    }
  };
  return (
    <Dialog
      className="org-dialog"
      title={title}
      aria-label={title}
      aria-modal="true"
      data-org-connect-dialog
      data-org-provider={provider}
      busy={busy}
      onClose={onClose}
      footer={(
        <>
          <Button tone="secondary" onClick={onClose} disabled={busy} data-dialog-focus>Cancel</Button>
          <Button tone="primary" busy={busy} onClick={() => void submit()}>Connect {providerName}</Button>
        </>
      )}
    >
      <p>Use a separate Admin API key with read access to your organization’s usage and costs.</p>
      <form
        className="org-form"
        data-org-connect-form
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <label className="org-field">
          <span>Provider</span>
          <select
            aria-label="Provider"
            data-org-provider-select
            value={provider}
            disabled={busy}
            onChange={(event) => {
              const next = event.target.value;
              if (next === provider) return;
              setProvider(next);
              setError(null);
              setKey("");
              setOrgId("");
              setLabel("");
              setBaseUrl("");
            }}
          >
            {supported.map((entry) => (
              <option key={entry.provider} value={entry.provider}>{orgProviderLabel(entry.provider)}</option>
            ))}
          </select>
        </label>
        <label className="org-field">
          <span>Admin API key</span>
          <input
            type="password"
            autoComplete="off"
            required
            aria-required="true"
            aria-label="Admin API key"
            data-org-key-input
            value={key}
            onChange={(event) => setKey(event.target.value)}
          />
          <small>Orbyn stores this key in the system keychain, separate from model keys, and never shows it again.</small>
        </label>
        <details className="org-advanced">
          <summary>Optional details</summary>
          <div className="org-form">
            <label className="org-field">
              <span>Organization ID</span>
              <input
                autoComplete="off"
                aria-label="Organization ID"
                data-org-org-id-input
                value={orgId}
                onChange={(event) => setOrgId(event.target.value)}
              />
              {provider === "openai" && <small>Sent in the OpenAI-Organization header.</small>}
              {provider === "anthropic" && <small>Orbyn saves this ID with the connection and doesn’t send it to Anthropic.</small>}
            </label>
            <label className="org-field">
              <span>Label</span>
              <input
                placeholder="Atlas Example Org"
                autoComplete="off"
                aria-label="Label"
                data-org-label-input
                value={label}
                onChange={(event) => setLabel(event.target.value)}
              />
            </label>
            <label className="org-field">
              <span>Base URL</span>
              <input
                placeholder={provider === "anthropic" ? "https://api.anthropic.com" : "https://api.openai.com"}
                autoComplete="off"
                aria-label="Base URL"
                data-org-base-url-input
                value={baseUrl}
                onChange={(event) => setBaseUrl(event.target.value)}
              />
              <small>https://, or http:// only for localhost or loopback hosts. No embedded credentials, query or fragment.</small>
            </label>
            {current && current.api_endpoints.length > 0 && (
              <div className="org-endpoints">
                {current.api_endpoints.map((endpoint) => <code key={endpoint}>{endpoint}</code>)}
              </div>
            )}
          </div>
        </details>
      </form>
      <p className="org-dialog-note">Disconnecting won’t affect chat.</p>
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}

export function DisconnectOrgBillingDialog({ connection, onClose, onConfirm }: {
  connection: OrgBillingConnection;
  onClose(): void;
  onConfirm(): Promise<void>;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const provider = orgProviderLabel(connection.provider);
  const name = connection.label || connection.org_id || provider;
  const title = `Disconnect ${provider} organization billing?`;
  const confirm = async () => {
    setBusy(true);
    setError(null);
    try {
      await onConfirm();
      onClose();
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : "Organization billing could not be disconnected. Try again.");
      setBusy(false);
    }
  };
  return (
    <Dialog
      className="org-dialog"
      title={title}
      aria-label={title}
      aria-modal="true"
      data-org-disconnect-dialog
      data-org-provider={connection.provider}
      busy={busy}
      onClose={onClose}
      footer={(
        <>
          <Button tone="secondary" onClick={onClose} disabled={busy} data-dialog-focus>Cancel</Button>
          <Button tone="danger" busy={busy} onClick={() => void confirm()}>Disconnect</Button>
        </>
      )}
    >
      <p>Remove the Admin API key for <b>{name}</b> from the system keychain and delete this connection. Organization statements and reconciliation stop updating.</p>
      <ul className="org-key-list">
        <li><span>Local measured usage, estimates and imported history stay on this device.</span></li>
        <li><span>Chat and model connections are not affected.</span></li>
        <li><span>You can reconnect at any time with a new Admin API key.</span></li>
      </ul>
      <p className="org-sub">If the keychain refuses to delete the key, the connection stays listed so you can retry. Nothing is forgotten quietly.</p>
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}
