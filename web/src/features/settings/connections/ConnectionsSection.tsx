import { useEffect, useRef } from "react";
import type { EngineStatus } from "../../../api/types";
import type { AccountSyncView } from "../../../generated/AccountSyncView";
import { checkConnectionNow, useConnection } from "../../../product/state/connection";
import { routeHref } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { useSignedInAccount } from "../../account";
import { listLine, useEngineHosts, type HostRow } from "../../enginehost";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";
import "./connections.css";

export type ConnectionPillState = "connected" | "disconnected" | "unavailable";

const PILL_LABELS: Record<ConnectionPillState, string> = {
  connected: "Connected",
  disconnected: "Disconnected",
  unavailable: "Unavailable",
};

const TIER_LABELS: Record<EngineStatus["tier"], string> = {
  native: "Native",
  acp: "ACP",
  agui: "AG-UI",
  terminal: "Terminal",
};

const cap = (text: string, max = 160): string => (text.length > max ? `${text.slice(0, max)}…` : text);

export function hostConnectionStatus(row: HostRow): ConnectionPillState {
  switch (row.state) {
    case "running":
      return "connected";
    case "not_started":
    case "stopped":
    case "not_used":
    case "starting":
      return "disconnected";
    case "crashed":
    case "restarting":
    case "cant_start":
    case "version_mismatch":
    default:
      return "unavailable";
  }
}

export function providerConnectionStatus(engine: EngineStatus): ConnectionPillState {
  if (!engine.installed || engine.start_issue?.kind === "failed" || Boolean(engine.problem)) {
    return "unavailable";
  }
  if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out") {
    return "disconnected";
  }
  return "connected";
}

function providerDescription(engine: EngineStatus): string {
  const tier = TIER_LABELS[engine.tier] ?? engine.tier;
  const version = engine.version ? `v${engine.version}` : null;
  if (!engine.installed) {
    return [tier, engine.problem ? cap(engine.problem) : "Not installed on this computer"].filter(Boolean).join(" · ");
  }
  if (engine.start_issue?.kind === "failed") {
    return [tier, version, cap(engine.start_issue.message)].filter(Boolean).join(" · ");
  }
  if (engine.problem) {
    return [tier, version, cap(engine.problem)].filter(Boolean).join(" · ");
  }
  if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out") {
    const issue = engine.start_issue?.kind === "signed_out" ? cap(engine.start_issue.message) : "Not signed in";
    return [tier, version, issue].filter(Boolean).join(" · ");
  }
  const auth = engine.auth === "logged_in" ? "Signed in" : "Ready";
  return [tier, version, auth].filter(Boolean).join(" · ");
}

function accountSyncStatus(sync: AccountSyncView): { state: ConnectionPillState; detail: string } {
  const refused = sync.kind === "paused" && (sync.reason === "zone_failed" || sync.reason === "too_large");
  if (refused || sync.kind === "throttled") {
    return { state: "unavailable", detail: refused ? "Sync rejected by server. Settings stay on this device." : "Sync temporarily throttled." };
  }
  switch (sync.kind) {
    case "online":
      return { state: "connected", detail: sync.waiting > 0 ? "Syncing settings changes." : "Synced across your signed-in devices." };
    case "syncing":
    case "signing_in":
      return { state: "connected", detail: "Syncing settings with your Orbyn account." };
    case "offline":
      return { state: "disconnected", detail: "Offline — changes stay on this device until you’re back." };
    case "paused":
      return { state: "disconnected", detail: "Sync is paused." };
    case "not_connected":
      return { state: "disconnected", detail: "Not connected — settings stay local to this device." };
    case "signed_out":
      return { state: "disconnected", detail: "Signed out." };
  }
}

export function StatusPill({ status }: { status: ConnectionPillState }) {
  return (
    <span className="conn-def-pill" data-status={status}>
      {PILL_LABELS[status]}
    </span>
  );
}

export interface ConnectionsViewProps {
  offline: boolean;
  serviceDown: boolean;
  restarting: boolean;
  remote: boolean;
  hosts: HostRow[] | null;
  engines: EngineStatus[] | null;
  accountSync?: AccountSyncView | null;
  onCheckConnection(): void;
}

/** Pure read-only Connections view; rendered by both the live Settings section and dev-only previews. */
export function ConnectionsView({
  offline,
  serviceDown,
  restarting,
  remote,
  hosts,
  engines,
  accountSync = null,
  onCheckConnection,
}: ConnectionsViewProps) {
  const detailsRef = useRef<HTMLDetailsElement | null>(null);
  useEffect(() => {
    const el = detailsRef.current;
    if (!el) return;
    const onReveal = () => { el.open = true; };
    el.addEventListener("reveal-setting", onReveal);
    return () => el.removeEventListener("reveal-setting", onReveal);
  }, []);
  const serviceStatus: ConnectionPillState = offline ? "disconnected" : serviceDown ? "unavailable" : "connected";
  const serviceDescription = offline
    ? "Offline — waiting for network connection."
    : serviceDown
      ? (restarting ? "Restarting the Orbyn service. Drafts are kept." : "Can’t reach the Orbyn service.")
      : (remote ? "Connected to the remote Orbyn service." : "Reachable on this computer.");

  const accountRow = accountSync ? accountSyncStatus(accountSync) : null;

  return (
    <div className="conn-view">
      <div className="conn-bar" id="connections-view" tabIndex={-1}>
        <p className="conn-lead">
          Read-only local connection status. Credentials stay hidden. Manage{" "}
          <a className="conn-lead-link" href={routeHref({ name: "plugins", plugin: "mcp" })}>MCP &amp; Connectors in Plugins</a>.
        </p>
      </div>

      <SettingGroup title="Device & service">
        <SettingRow
          title={settingsLabel("connections-device-network")}
          description={offline ? "Offline — messages queue and send when you’re back" : "Online — this device can reach the network."}
        >
          <StatusPill status={offline ? "disconnected" : "connected"} />
        </SettingRow>
        <SettingRow
          title={settingsLabel("connections-orbyn-service")}
          description={serviceDescription}
        >
          <span className="conn-service-actions">
            <Button small onClick={onCheckConnection}>Check again</Button>
            <StatusPill status={serviceStatus} />
          </span>
        </SettingRow>
        {accountRow ? (
          <SettingRow title="Account sync" description={accountRow.detail}>
            <StatusPill status={accountRow.state} />
          </SettingRow>
        ) : null}
      </SettingGroup>

      <details ref={detailsRef} className="conn-disclosure">
        <summary>Provider &amp; host details</summary>
        <section className="setting-group" aria-labelledby="connections-engine-hosts">
          <h2 id="connections-engine-hosts" tabIndex={-1}>{settingsLabel("connections-engine-hosts")}</h2>
          {hosts === null ? (
            <p className="conn-empty">No engine hosts reported by this service.</p>
          ) : hosts.length === 0 ? (
            <p className="conn-empty">No engine hosts active.</p>
          ) : (
            <div className="set-tbl conn-tbl" role="table" aria-label="Engine hosts">
              <div role="row" className="set-tr h conn-row">
                <span role="columnheader">Host</span>
                <span role="columnheader">Status</span>
              </div>
              {hosts.map((row) => (
                <div key={row.id} role="row" className="set-tr conn-row">
                  <span role="cell" className="conn-row-meta">
                    <span className="conn-row-title">{row.name}</span>
                    {row.state === "not_started" ? null : <span className="conn-row-sub">{listLine(row)}</span>}
                  </span>
                  <span role="cell">
                    <StatusPill status={hostConnectionStatus(row)} />
                  </span>
                </div>
              ))}
            </div>
          )}
        </section>

        <section className="setting-group" aria-labelledby="connections-installed-providers">
          <h2 id="connections-installed-providers" tabIndex={-1}>{settingsLabel("connections-installed-providers")}</h2>
          {engines === null ? (
            <p className="conn-empty">Loading installed providers…</p>
          ) : engines.length === 0 ? (
            <p className="conn-empty">No providers detected on this computer.</p>
          ) : (
            <div className="set-tbl conn-tbl" role="table" aria-label="Installed providers">
              <div role="row" className="set-tr h conn-row">
                <span role="columnheader">Provider</span>
                <span role="columnheader">Status</span>
              </div>
              {engines.map((engine) => (
                <div key={engine.id} role="row" className="set-tr conn-row">
                  <span role="cell" className="conn-row-meta">
                    <span className="conn-row-title">{engine.name}</span>
                    <span className="conn-row-sub">{providerDescription(engine)}</span>
                  </span>
                  <span role="cell">
                    <StatusPill status={providerConnectionStatus(engine)} />
                  </span>
                </div>
              ))}
            </div>
          )}
        </section>
      </details>
    </div>
  );
}

/** Settings › Connections: read-only view backed by live connection, engine-host, provider, and account sync state. */
export function ConnectionsSection() {
  const offline = useConnection((state) => state.offline) || (typeof navigator !== "undefined" && navigator.onLine === false);
  const serviceDown = useConnection((state) => state.serviceDown);
  const restarting = useConnection((state) => state.restarting);
  const remote = useConnection((state) => state.remote);
  const { hosts } = useEngineHosts();
  const engines = useWorkspace((state) => state.engines.data);
  const signedIn = useSignedInAccount();

  return (
    <ConnectionsView
      offline={offline}
      serviceDown={serviceDown}
      restarting={restarting}
      remote={remote}
      hosts={hosts}
      engines={engines}
      accountSync={signedIn?.view.sync ?? null}
      onCheckConnection={checkConnectionNow}
    />
  );
}
