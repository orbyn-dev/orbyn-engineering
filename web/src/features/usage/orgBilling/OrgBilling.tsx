import { useState } from "react";
import { Button } from "../../../ui/controls";
import type { OrgBillingConnection, OrgBillingProviderSupport } from "../api";
import { ReadingTag } from "../UsageParts";
import { ConnectOrgBillingDialog, DisconnectOrgBillingDialog } from "./OrgBillingDialogs";
import { formatUtcDate, formatUtcTime, orgAttentionMessage, orgProviderLabel } from "./orgBillingFormat";
import type { OrgBillingController } from "./useOrgBilling";

export { orgStatementCard } from "./orgBillingFormat";

export function OrgBillingRow({ org }: { org: OrgBillingController }) {
  const connected = org.connections.find((entry) => entry.status === "connected");
  if (connected) {
    const provider = orgProviderLabel(connected.provider);
    const name = connected.label || connected.org_id;
    const who = name ? `${name} · ${provider}` : provider;
    return (
      <tr>
        <td><b>Organization reporting</b></td>
        <td>Connected</td>
        <td><ReadingTag tone="measured">Connected</ReadingTag> {who}. Organization statement shown below; org-wide and never added to local estimates or attributed to bots.</td>
      </tr>
    );
  }
  if (!org.overview && org.failure) {
    return (
      <tr>
        <td><b>Organization reporting</b></td>
        <td>Unavailable</td>
        <td><ReadingTag tone="unavailable">Unavailable</ReadingTag> {org.failure.message}</td>
      </tr>
    );
  }
  const attention = org.connections.find((entry) => entry.status !== "disconnected");
  if (attention) {
    return (
      <tr>
        <td><b>Organization reporting</b></td>
        <td>Needs attention</td>
        <td><ReadingTag tone="unknown">Needs attention</ReadingTag> {orgAttentionMessage(attention)}</td>
      </tr>
    );
  }
  return (
    <tr>
      <td><b>Organization reporting</b></td>
      <td>Not connected</td>
      <td><ReadingTag tone="unavailable">Not connected</ReadingTag> Optional organization billing — not connected. Connect OpenAI or Anthropic below.</td>
    </tr>
  );
}

function DisconnectedOrg({ providers, onConnect }: {
  providers: readonly OrgBillingProviderSupport[];
  onConnect(provider: string): void;
}) {
  const supported = providers.filter((entry) => entry.supported);
  const unsupported = providers.filter((entry) => !entry.supported);
  return (
    <section className="org-section" aria-label="Organization reporting" data-org-billing="disconnected" data-org-status="disconnected">
      <div className="org-head">
        <h3>Organization reporting</h3>
        <span className="pill">Not connected</span>
      </div>
      <p className="org-sub">Optional, read-only organization statements from a supported provider. Kept separate from local estimates and never attributed to individual bots. Requires a separate Admin API key stored in the system keychain.</p>
      {supported.map((entry, index) => (
        <div className="org-provider" key={entry.provider} data-org-provider={entry.provider} data-org-support="supported">
          <div className="org-provider-head">
            <b>{orgProviderLabel(entry.provider)}</b>
            <span className="pill org-pill-good">Supported</span>
            <span className="grow" />
            <Button small tone={index === 0 ? "primary" : "secondary"} data-org-connect={entry.provider} onClick={() => onConnect(entry.provider)}>
              Connect {orgProviderLabel(entry.provider)}
            </Button>
          </div>
          <p>{entry.reason}</p>
          <div className="org-endpoints">
            {entry.api_endpoints.map((endpoint) => <code key={endpoint}>{endpoint}</code>)}
          </div>
        </div>
      ))}
      {unsupported.length > 0 ? (
        <details className="org-unsupported">
          <summary>Other providers ({unsupported.length}) are not supported for organization billing</summary>
          <ul className="org-key-list">
            {unsupported.map((entry) => (
              <li key={entry.provider}><b>{orgProviderLabel(entry.provider)}</b> — {entry.reason}</li>
            ))}
          </ul>
        </details>
      ) : null}
    </section>
  );
}

function AttentionOrg({ connection, onReconnect, onDisconnect, onRetry }: {
  connection: OrgBillingConnection;
  onReconnect(): void;
  onDisconnect(): void;
  onRetry(): void;
}) {
  const retryable = connection.status === "keychain_unavailable" || connection.status === "keychain_blocked" || connection.status === "keychain_failed";
  const label = orgProviderLabel(connection.provider);
  return (
    <section className="org-section" aria-label="Organization reporting" data-org-billing="disconnected" data-org-status={connection.status} data-org-provider={connection.provider}>
      <div className="org-head">
        <h3>Organization reporting</h3>
        <span className="pill pill-warn">Needs attention</span>
        <span className="grow" />
        {retryable ? <Button small onClick={onRetry}>Retry</Button> : null}
        <Button small onClick={onReconnect}>Reconnect</Button>
        <Button small tone="danger" data-org-disconnect onClick={onDisconnect}>Disconnect</Button>
      </div>
      <div className="org-provider" data-org-provider={connection.provider} data-org-support="supported">
        <div className="org-provider-head">
          <b>{label}</b>
          <span className="pill pill-warn">Needs attention</span>
        </div>
        <p>{orgAttentionMessage(connection)}</p>
      </div>
    </section>
  );
}

function ConnectedShell({ connection, onDisconnect }: { connection: OrgBillingConnection; onDisconnect(): void }) {
  const provider = connection.provider;
  const label = orgProviderLabel(provider);
  const connectedMeta = connection.connected_at ? `Connected ${formatUtcDate(connection.connected_at)} · ${formatUtcTime(connection.connected_at)}` : null;
  return (
    <section className="org-section" aria-label="Organization reporting" data-org-billing="connected" data-org-status="connected" data-org-provider={provider} data-org-org-id={connection.org_id} data-org-label={connection.label}>
      <div className="org-head">
        <h3>Organization reporting</h3>
        <span className="pill org-pill-good">Connected</span>
        <span className="grow" />
        <Button small tone="danger" data-org-disconnect onClick={onDisconnect}>Disconnect</Button>
      </div>
      <p className="org-sub">
        {connection.label || label}
        {connection.org_id ? <> · <code>{connection.org_id}</code></> : null}
        {connectedMeta ? ` · ${connectedMeta}` : null}
        {connection.last_synced_at ? ` · Last synced ${formatUtcTime(connection.last_synced_at)}` : null}
        {" · Admin API key stored in the system keychain under Orbyn’s org-billing namespace."}
      </p>
    </section>
  );
}

export function OrgBilling({ org }: { org: OrgBillingController }) {
  const [connectFor, setConnectFor] = useState<{ provider: string; existing?: OrgBillingConnection } | null>(null);
  const [disconnectFor, setDisconnectFor] = useState<OrgBillingConnection | null>(null);
  const { overview, loading, failure, connections, providers } = org;
  const active = connections.filter((entry) => entry.status !== "disconnected");
  const openConnect = (provider: string, existing?: OrgBillingConnection) => setConnectFor(existing ? { provider, existing } : { provider });
  let body;
  if (!overview) {
    body = (
      <section className="org-section" aria-label="Organization reporting" data-org-billing="disconnected" data-org-status={loading ? "loading" : "error"}>
        <div className="org-head">
          <h3>Organization reporting</h3>
          <span className="pill">{loading ? "Checking…" : "Unavailable"}</span>
        </div>
        {failure ? (
          <div className="usage-callout usage-callout-alert" role="alert">
            <b>Couldn’t load organization billing</b>
            <p>{failure.message} <Button small onClick={() => void org.load()}>Retry</Button></p>
          </div>
        ) : (
          <p className="org-sub">Checking organization billing connections…</p>
        )}
      </section>
    );
  } else if (active.length > 0) {
    body = active.map((connection) => connection.status === "connected" ? (
      <ConnectedShell
        key={connection.provider}
        connection={connection}
        onDisconnect={() => setDisconnectFor(connection)}
      />
    ) : (
      <AttentionOrg
        key={connection.provider}
        connection={connection}
        onReconnect={() => openConnect(connection.provider, connection)}
        onDisconnect={() => setDisconnectFor(connection)}
        onRetry={() => void org.load()}
      />
    ));
  } else {
    body = <DisconnectedOrg providers={providers} onConnect={(provider) => openConnect(provider)} />;
  }
  return (
    <>
      {body}
      {connectFor && overview ? (
        <ConnectOrgBillingDialog
          providers={overview.providers}
          initialProvider={connectFor.provider}
          existing={connectFor.existing}
          onClose={() => setConnectFor(null)}
          onConnect={(provider, request) => org.connect(provider, request)}
        />
      ) : null}
      {disconnectFor ? (
        <DisconnectOrgBillingDialog
          connection={disconnectFor}
          onClose={() => setDisconnectFor(null)}
          onConfirm={() => org.disconnect(disconnectFor.provider)}
        />
      ) : null}
    </>
  );
}
