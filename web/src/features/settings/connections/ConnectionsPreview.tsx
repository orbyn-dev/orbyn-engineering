import type { EngineStatus } from "../../../api/types";
import type { EngineCapabilities } from "../../../generated/EngineCapabilities";
import type { HostRow } from "../../enginehost";
import { ConnectionsView } from "./ConnectionsSection";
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
        <ConnectionsView
          key={frame}
          offline={false}
          serviceDown={false}
          restarting={false}
          remote={false}
          hosts={SAMPLE_HOSTS}
          engines={SAMPLE_ENGINES}
          accountSync={{ kind: "online", waiting: 0, not_synced: 0, conflicts: 0 }}
          initialView={frame === "conn-compare" ? "compare" : "defs"}
          onCheckConnection={noop}
          onRetryService={noop}
        />
      </div>
    </main>
  );
}
