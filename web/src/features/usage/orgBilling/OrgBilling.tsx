import { useState } from "react";
import { Button } from "../../../ui/controls";
import type { OrgBillingConnection } from "../api";
import { ReadingTag, type ReadingTone } from "../UsageParts";
import { ConnectedOrg } from "./OrgBillingReconcile";
import { ConnectOrgBillingDialog, DisconnectOrgBillingDialog } from "./OrgBillingDialogs";
import { orgAttentionMessage, orgMoney, orgProviderLabel } from "./orgBillingFormat";
import { binding, type OrgBillingController } from "./useOrgBilling";
import { formatCount } from "../usageReadings";

export function OrgBillingRow({ org }: { org: OrgBillingController }) {
  const connected = org.connections.find((entry) => entry.status === "connected");
  const report = connected && org.reports[connected.provider];
  const row = (status: string, tone: ReadingTone, detail: string) => (
    <tr>
      <td><b>Organization reporting</b></td>
      <td>{report ? (
        <><b>{orgMoney(report.org_statement.costs_by_currency)}</b> <small>{formatCount(Number(report.org_statement.tokens))} tokens</small></>
      ) : "—"}</td>
      <td><ReadingTag tone={tone}>{status}</ReadingTag> {detail}</td>
    </tr>
  );
  if (connected) {
    const provider = orgProviderLabel(connected.provider);
    const name = connected.label || connected.org_id;
    const who = name ? `${name} · ${provider}` : provider;
    return row("Connected", "measured", `${who}.`);
  }
  if (!org.overview) {
    if (org.failure) return row("Unavailable", "unavailable", "Review the error and retry below.");
    return row("Checking…", "unknown", "");
  }
  const attention = org.connections.find((entry) => entry.status !== "disconnected");
  if (attention) return row("Needs attention", "unknown", orgAttentionMessage(attention));
  const canConnect = org.providers.some((entry) => entry.supported);
  return row("Not connected", "unavailable", canConnect ? "Optional. Connect a provider below." : "No supported providers.");
}

function DisconnectedOrg({ org }: { org: OrgBillingController }) {
  const [connectFor, setConnectFor] = useState<string | null>(null);
  const { providers } = org;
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
            <Button small tone={index === 0 ? "primary" : "secondary"} data-org-connect={entry.provider} onClick={() => setConnectFor(entry.provider)}>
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
      {connectFor ? (
        <ConnectOrgBillingDialog
          providers={providers}
          initialProvider={connectFor}
          onClose={() => setConnectFor(null)}
          onConnect={org.connect}
        />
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
  const retryable = connection.status === "keychain_unavailable" || connection.status === "keychain_blocked" || connection.status === "keychain_access_denied" || connection.status === "keychain_failed";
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

// Keep a confirmation or key draft with the connection that opened it. A
// delayed overview can replace that account while a dialog is still open.
function ActiveOrg({ org, connection }: { org: OrgBillingController; connection: OrgBillingConnection }) {
  const [dialog, setDialog] = useState<"connect" | "disconnect" | null>(null);
  const reconnect = () => setDialog("connect");
  const disconnect = () => setDialog("disconnect");
  return (
    <>
      {connection.status === "connected" ? (
        <ConnectedOrg connection={connection} org={org} providers={org.providers}
          onUpdateKey={reconnect} onDisconnect={disconnect} />
      ) : (
        <AttentionOrg connection={connection} onReconnect={reconnect}
          onDisconnect={disconnect} onRetry={() => void org.load()} />
      )}
      {dialog === "connect" ? (
        <ConnectOrgBillingDialog
          providers={org.providers}
          initialProvider={connection.provider}
          existing={connection}
          onClose={() => setDialog(null)}
          onConnect={org.connect}
        />
      ) : null}
      {dialog === "disconnect" ? (
        <DisconnectOrgBillingDialog
          connection={connection}
          onClose={() => setDialog(null)}
          onConfirm={() => org.disconnect(connection.provider)}
        />
      ) : null}
    </>
  );
}

export function OrgBilling({ org }: { org: OrgBillingController }) {
  const { overview, loading, failure, connections } = org;
  const active = connections.filter((entry) => entry.status !== "disconnected");
  if (!overview) {
    return (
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
  }
  if (active.length === 0) return <DisconnectedOrg org={org} />;
  return active.map((connection) => (
    <ActiveOrg key={binding(connection)} org={org} connection={connection} />
  ));
}
