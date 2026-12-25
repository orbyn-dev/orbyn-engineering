import type { EngineStatus } from "../../../api/types";
import type { EngineCapabilities } from "../../../generated/EngineCapabilities";
import { routeHref } from "../../../product/state/route";
import { Button } from "../../../ui/controls";
import type { HostRow } from "../../enginehost";
import { ConnectionStatusView, StatusPill, type ConnectionPillState } from "../maintenance/ConnectionStatusBlock";
import type { ConnectionPreviewFrame } from "./previewNames";
import "./connections.css";
import "./preview.css";

const SAMPLE_CAPABILITIES: EngineCapabilities = {
  streaming: true,
  approvals: true,
  resume: true,
  mcp: true,
  sandbox: true,
  managed: true,
  skill_delivery: [],
  goal_control: false,
  decline_feedback: false,
  permission_modes: ["supervised"],
  background_tasks: false,
  stop_task: false,
  steer: false,
  fork: false,
  revert: false,
};

const SAMPLE_HOSTS: HostRow[] = [
  {
    id: "claude",
    name: "Claude Code",
    state: "running",
    host_version: "0.1.0",
    protocol: 1,
    pooled: true,
    can_retry: false,
  },
  {
    id: "muse",
    name: "Muse",
    state: "stopped",
    stopped_at: "2026-12-06T14:00:00Z",
    can_retry: false,
  },
  {
    id: "codex",
    name: "Codex",
    state: "crashed",
    stopped_at: "2026-12-06T14:15:00Z",
    failed_threads: 1,
    can_retry: true,
  },
];

const SAMPLE_ENGINES: EngineStatus[] = [
  {
    id: "claude",
    name: "Claude Code",
    tier: "native",
    capabilities: SAMPLE_CAPABILITIES,
    installed: true,
    path: "/opt/homebrew/bin/claude",
    version: "2.1.318",
    auth: "logged_in",
    installer: "homebrew",
    latest: null,
    support: "tested",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
  },
  {
    id: "goose",
    name: "Goose",
    tier: "acp",
    capabilities: SAMPLE_CAPABILITIES,
    installed: true,
    path: "/opt/homebrew/bin/goose",
    version: "1.4.0",
    auth: "logged_out",
    installer: "homebrew",
    latest: null,
    support: "tested",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
  },
  {
    id: "codex",
    name: "Codex",
    tier: "native",
    capabilities: { ...SAMPLE_CAPABILITIES, managed: false, approvals: false },
    installed: false,
    path: null,
    version: null,
    auth: "unknown",
    installer: "unknown",
    latest: null,
    support: "tested",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: "Program not found on this computer",
  },
];

const noop = () => undefined;

interface CompareDefinition {
  id: string;
  title: string;
  status: ConnectionPillState;
  tone: "neutral" | "danger";
  message: string;
  note?: string;
  action?: { label: string; primary?: boolean; onClick(): void };
}

const COMPARE_CARDS: readonly CompareDefinition[] = [
  {
    id: "offline",
    title: "Offline",
    status: "disconnected",
    tone: "neutral",
    message: "You’re offline. Messages queue and send when you’re back.",
    note: "No action needed",
  },
  {
    id: "service-unreachable",
    title: "Orbyn service unreachable",
    status: "unavailable",
    tone: "danger",
    message: "Can’t reach the Orbyn service.",
    action: { label: "Check again", primary: true, onClick: noop },
  },
  {
    id: "one-service-unreachable",
    title: "One service unreachable",
    status: "unavailable",
    tone: "danger",
    message: "Can’t reach GitHub.",
    action: { label: "Retry", onClick: noop },
  },
  {
    id: "paired-machine",
    title: "Paired machine",
    status: "disconnected",
    tone: "neutral",
    message: "MacBook Pro is offline",
    note: "Names the machine · threads resume when it’s back",
  },
];

const CAPABILITY_MATRIX: readonly { dimension: string; local: string; hosted: string }[] = [
  { dimension: "Process", local: "Direct CLI or local session", hosted: "Managed orbyn-engine-host process" },
  { dimension: "Status states", local: "Installed, version, sign-in state", hosted: "Running, starting, stopped, crashed, restarting, mismatch" },
  { dimension: "Capabilities", local: "Turn execution & model listing", hosted: "Steer, fork, background work, roll back, usage reporting" },
  { dimension: "When device is offline", local: "Queued messages wait on this device", hosted: "Local host stays reachable; remote integrations wait" },
  { dimension: "Credentials", local: "Provider’s own sign-in (never shown here)", hosted: "System keychain or provider sign-in (never shown here)" },
  { dimension: "Recovery", local: "Re-check installed provider status", hosted: "Automatic restart or Try again" },
];

function ConnectionsComparePreview() {
  return (
    <div className="conn-view">
      <div className="conn-bar" id="connections-view" tabIndex={-1}>
        <p className="conn-lead">
          Read-only local connection status. Credentials stay hidden. Manage{" "}
          <a className="conn-lead-link" href={routeHref({ name: "plugins", plugin: "mcp" })}>MCP &amp; Connectors in Plugins</a>.
        </p>
      </div>
      <section className="setting-group" aria-labelledby="conn-compare-heading">
        <h2 id="conn-compare-heading">Connection states</h2>
        <p className="conn-lead">How Orbyn distinguishes device, service, integration, and paired-machine states.</p>
        <div className="conn-compare-grid">
          {COMPARE_CARDS.map((card) => (
            <article key={card.id} className="conn-compare-card" data-tone={card.tone}>
              <div className="conn-compare-head">
                <h3>{card.title}</h3>
                <StatusPill status={card.status} />
              </div>
              <p className="conn-compare-msg">{card.message}</p>
              <div className="conn-compare-foot">
                {card.note ? <p className="conn-compare-note">{card.note}</p> : <span />}
                {card.action ? (
                  <Button small tone={card.action.primary ? "primary" : "secondary"} onClick={card.action.onClick}>
                    {card.action.label}
                  </Button>
                ) : null}
              </div>
            </article>
          ))}
        </div>
      </section>
      <section className="setting-group" aria-labelledby="conn-matrix-heading">
        <h2 id="conn-matrix-heading">Local vs hosted engines</h2>
        <div className="conn-matrix-wrap">
          <table className="conn-matrix" aria-label="Local vs hosted engines">
            <thead>
              <tr>
                <th scope="col">Capability</th>
                <th scope="col">Local engine</th>
                <th scope="col">Hosted engine</th>
              </tr>
            </thead>
            <tbody>
              {CAPABILITY_MATRIX.map((row) => (
                <tr key={row.dimension}>
                  <th scope="row">{row.dimension}</th>
                  <td>{row.local}</td>
                  <td>{row.hosted}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
}

/** Dev-only preview page for `conn-defs` and `conn-compare` using static sample data and zero network calls. */
export default function ConnectionsPreview({ frame }: { frame: ConnectionPreviewFrame }) {
  return (
    <main className="conn-preview-stage" data-frame={frame}>
      <div className="conn-preview-frame settings-page">
        <header className="conn-preview-head">
          <h1>Connections</h1>
          <nav className="conn-preview-nav" aria-label="Connection preview frames">
            <a href="#/preview/connections/conn-defs" aria-current={frame === "conn-defs" ? "page" : undefined}>
              conn-defs
            </a>
            <a href="#/preview/connections/conn-compare" aria-current={frame === "conn-compare" ? "page" : undefined}>
              conn-compare
            </a>
            <span className="conn-preview-badge">Sample data</span>
          </nav>
        </header>
        {frame === "conn-compare" ? (
          <ConnectionsComparePreview />
        ) : (
          <ConnectionStatusView
            key={frame}
            offline={false}
            serviceDown={false}
            restarting={false}
            remote={false}
            hosts={SAMPLE_HOSTS}
            engines={SAMPLE_ENGINES}
            accountSync={{ kind: "online", waiting: 0, not_synced: 0, conflicts: 0 }}
            onCheckConnection={noop}
          />
        )}
      </div>
    </main>
  );
}
