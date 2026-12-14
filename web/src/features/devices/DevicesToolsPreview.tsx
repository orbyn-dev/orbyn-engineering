import { Circle, Loader2, RefreshCw, Shield, Smartphone, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { canSendPersonKey } from "../../api/personKey";
import { IconButton, Pill } from "../../ui/controls";
import { loadDevMock } from "../../product/devMocks";
import { useUi } from "../../product/state/ui";
import { DevicesPanel } from "./DevicesPanel";
import { setDevicesApi } from "./api";
import type { Device, DevicesApi } from "./contract";
import { stateLabel } from "./model";
import { setDevicesPlannedApi, type DevicesPlannedApi } from "./planned";
import { agentApi, setAgentApi, type AgentApi, type AgentDeviceDecision, type AgentDeviceGrant, type AgentDeviceRequest } from "./agentApi";
import { AgentDeviceChip, AgentPermissionCard } from "./agent/AgentDevice";
import { useAgentAccess } from "./agent/useAgentAccess";
import { DeviceToolsDrawer, DeviceToolsPlatforms, type ToolTab } from "./tools/DeviceTools";
import { setDeviceToolsApi, type DeviceElements, type DeviceToolsApi } from "./toolsApi";
import "./DevicesToolsPreview.css";

/** The preview frames this file owns. `DevicesPreview` adds them to its frame list in one line. */
export const TOOLS_FRAMES = [
  "device-tools-appearance",
  "device-tools-text",
  "device-tools-accessibility",
  "device-tools-accessibility-elements",
  "device-tools-accessibility-loading",
  "device-tools-accessibility-empty",
  "device-tools-accessibility-truncated",
  "device-tools-accessibility-error-refused",
  "device-tools-accessibility-error-adb",
  "device-tools-accessibility-error-not-ready",
  "device-tools-location",
  "device-tools-permissions",
  "device-tools-push",
  "device-tools-push-android",
  "device-tools-platforms",
  "device-tools-unavailable",
  "device-agent-permission",
  "device-agent-permission-lead",
  "device-agent-permission-granted",
  "device-agent-permission-revoked",
  "device-agent-off",
  "device-agent-panel-waiting",
  "device-agent-panel-waiting-several",
  "device-agent-panel-answered",
  "device-agent-panel-lead",
] as const;

/**
 * The Devices-panel frames (H27 step 1) draw the same stage as the thread frames they were cloned from; the panel's own
 * card or row is the real panel's, and the thread beside it is the Planned one.
 */
const PANEL_FRAMES: Record<string, string> = {
  "device-agent-panel-waiting": "device-agent-permission",
  "device-agent-panel-waiting-several": "device-agent-permission",
  "device-agent-panel-answered": "device-agent-permission-granted",
  "device-agent-panel-lead": "device-agent-permission-lead",
};
const baseFrame = (frame: string): string => PANEL_FRAMES[frame] ?? frame;

const TOOL_TABS: Record<string, ToolTab> = {
  "device-tools-appearance": "appearance",
  "device-tools-text": "text",
  "device-tools-accessibility": "accessibility",
  "device-tools-accessibility-elements": "accessibility",
  "device-tools-accessibility-loading": "accessibility",
  "device-tools-accessibility-empty": "accessibility",
  "device-tools-accessibility-truncated": "accessibility",
  "device-tools-accessibility-error-refused": "accessibility",
  "device-tools-accessibility-error-adb": "accessibility",
  "device-tools-accessibility-error-not-ready": "accessibility",
  "device-tools-location": "location",
  "device-tools-permissions": "permissions",
  "device-tools-push": "push",
  "device-tools-push-android": "push",
  "device-tools-unavailable": "appearance",
};

const isAgentFrame = (frame: string): boolean => frame.startsWith("device-agent-");

/** The three mock hooks a frame seeds; the mock itself is only loaded by the dynamic import below. */
interface ElementsMock {
  setElements(elements: DeviceElements): void;
  failNextElements(code: string | null): void;
  holdNextElements(): () => void;
}

type ElementsSeed = (tools: ElementsMock, login: DeviceElements) => void;

const ELEMENT_SEEDS: Record<string, ElementsSeed> = {
  "device-tools-accessibility-loading": (tools) => { void tools.holdNextElements(); },
  "device-tools-accessibility-empty": (tools) => tools.setElements({ elements: [], truncated: false }),
  "device-tools-accessibility-truncated": (tools, login) => tools.setElements({
    elements: Array.from({ length: 500 }, (_, index) => ({ ...login.elements[index % login.elements.length]! })),
    truncated: true,
  }),
  "device-tools-accessibility-error-refused": (tools) => tools.failNextElements("tool_failed"),
  "device-tools-accessibility-error-adb": (tools) => tools.failNextElements("tool_missing"),
  "device-tools-accessibility-error-not-ready": (tools) => tools.failNextElements("device_not_booted"),
};

interface Seed {
  access: boolean;
  request: AgentDeviceRequest | null;
  requests?: AgentDeviceRequest[];
  grant: AgentDeviceGrant | null;
}

function agentSeed(named: string, device: Device): Seed {
  const frame = baseFrame(named);
  // These are the frame's own states: the permission frames show a person who has already turned access on. The default
  // mock stays off; drawing a frame seeds the state but never writes, so no render grants anything.
  if (named === "device-agent-panel-waiting-several") {
    const first: AgentDeviceRequest = { id: "req-1", agent: "Claude Code", device: device.name, thread: "preview-thread" };
    const second: AgentDeviceRequest = { id: "req-2", agent: "Claude Code", device: "iPad Pro", thread: "preview-thread-2" };
    return { access: true, request: second, requests: [first, second], grant: null };
  }
  if (frame === "device-agent-permission") {
    return { access: true, request: { id: "req-1", agent: "Claude Code", device: device.name, thread: "preview-thread" }, grant: null };
  }
  if (frame === "device-agent-permission-lead") {
    return { access: true, request: null, grant: { agent: "Claude Code", device: device.name, scope: "thread", thread: "preview-thread", by: "lead", mode: "Autopilot Full", paused: false } };
  }
  if (frame === "device-agent-permission-granted") {
    return { access: true, request: null, grant: { agent: "Claude Code", device: device.name, scope: "thread", thread: "preview-thread", paused: false } };
  }
  return { access: false, request: null, grant: null };
}

interface DeviceToolsApiMock extends DeviceToolsApi, ElementsMock {
  failNextRead(code: string): void;
}

interface DevicesToolsMockModule {
  stateFixture(state: "booted", platform?: "ios" | "android"): Device;
  createDevicesMock(options: { devices: Device[] }): DevicesApi;
  createDeviceToolsApiMock(options: { platform: "ios" | "android" }): DeviceToolsApiMock;
  deviceElementsFixture(): DeviceElements;
  createDevicesPlannedMock(): DevicesPlannedApi;
  createAgentDeviceApiMock(options: {
    access: boolean;
    request: AgentDeviceRequest | null;
    requests?: AgentDeviceRequest[];
    grant: AgentDeviceGrant | null;
  }): AgentApi;
}

/**
 * The dev-only frames for H26 and H27. It installs the device and Planned mocks and draws the real panel with the
 * drawer, or the thread's permission states. Nothing here is imported in a production build: the whole module sits
 * behind `__ORBYN_PREVIEWS__` through `DevicesPreview`.
 */
export function DevicesToolsPreview({ frame }: { frame: string }) {
  const [ready, setReady] = useState(false);
  const [device, setDevice] = useState<Device | null>(null);

  useEffect(() => {
    let live = true;
    setReady(false);
    void loadDevMock<DevicesToolsMockModule>("devices").then((m) => {
      if (!live || !m) return;
      // The elements frames are Android only (iOS is the plain device-tools-accessibility frame); the person presses
      // Read again, so each frame seeds the answer that press will get and never reads by itself.
      const android = frame === "device-tools-push-android" || frame.startsWith("device-tools-accessibility-");
      const chosen = android ? m.stateFixture("booted", "android") : m.stateFixture("booted");
      setDevice(chosen);
      setDevicesApi(m.createDevicesMock({ devices: [chosen] }));
      const tools = m.createDeviceToolsApiMock({ platform: chosen.platform });
      if (frame === "device-tools-unavailable") tools.failNextRead("not_found");
      const seeded = ELEMENT_SEEDS[frame];
      if (seeded) seeded(tools, m.deviceElementsFixture());
      setDeviceToolsApi(tools);
      setDevicesPlannedApi(m.createDevicesPlannedMock());
      if (isAgentFrame(frame)) {
        const seed = agentSeed(frame, chosen);
        setAgentApi(m.createAgentDeviceApiMock({ access: seed.access, request: seed.request, requests: seed.requests, grant: seed.grant }));
      } else {
        setAgentApi(null);
      }
      useUi.setState({ devices: { open: [chosen.id], active: chosen.id, names: {}, float: null } });
      setReady(true);
    });
    return () => {
      live = false;
      setDevicesApi(null);
      setDeviceToolsApi(null);
      setDevicesPlannedApi(null);
      setAgentApi(null);
    };
  }, [frame]);

  if (!ready || !device) return null;
  if (frame === "device-tools-platforms") return <PlatformsFrame />;
  if (isAgentFrame(frame)) return <AgentFrame frame={frame} device={device} />;
  return <ToolsFrame frame={frame} device={device} />;
}

function ToolsFrame({ frame, device }: { frame: string; device: Device }) {
  return (
    <div className="dtp-stage dtp-stage-tools">
      <div className="dvp-panel dtp-tools-panel">
        <DevicesPanel threadId="preview-thread" />
        <DeviceToolsDrawer device={device} initialTab={TOOL_TABS[frame] ?? "appearance"} onClose={() => {}} />
      </div>
    </div>
  );
}

function PlatformsFrame() {
  return (
    <div className="dtp-stage">
      <div className="dvp-panel dtp-platform-panel">
        <div className="dev">
          <div className="dev-head">
            <div className="dev-head-title"><b>Device</b><Pill>Planned</Pill></div>
            <div className="dev-head-actions">
              <IconButton label="Refresh devices" onClick={() => {}} disabled><RefreshCw size={14} aria-hidden /></IconButton>
            </div>
          </div>
          <DeviceToolsPlatforms />
        </div>
      </div>
    </div>
  );
}

function AgentFrame({ frame, device }: { frame: string; device: Device }) {
  return (
    <div className="dtp-stage dtp-stage-agent">
      <div className="dvp-panel dtp-agent-panel">
        <DevicesPanel threadId="preview-thread" />
      </div>
      <AgentThread frame={frame} device={device} />
    </div>
  );
}

function AgentThread({ frame: named, device }: { frame: string; device: Device }) {
  const frame = baseFrame(named);
  const read = useAgentAccess(frame);
  const data = read.status === "ready" ? read.data : null;
  const state = data?.state ?? null;
  const planned = data?.planned === true;
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  // One answer, one write: the state disables the buttons, and this ref also stops a second click in the same tick.
  const writing = useRef(false);
  const active = state?.enabled === true;
  const grant = active && state ? state.grant : null;
  const request = active && state ? state.request : null;
  const permissionFrame = frame === "device-agent-permission";
  const canWrite = canSendPersonKey();
  const readError = read.status === "error" ? read.error.message : "";
  const alert = failure || readError;

  const answer = async (decision: AgentDeviceDecision) => {
    if (!request || writing.current || busy || !canWrite) return;
    writing.current = true;
    setBusy(true);
    setFailure("");
    try {
      const next = await agentApi().answer(request.id, decision);
      read.setData({ state: next, planned: false });
      // The answer carries the new state; the quiet read after it is the panel's re-read of the next waiting request.
      read.refreshQuietly();
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "Couldn’t answer the request.");
    } finally {
      writing.current = false;
      setBusy(false);
    }
  };

  const waiting = permissionFrame && request !== null && !grant;
  const status = grant ? "running" : waiting ? "waiting" : null;

  return (
    <div className="dtp-thread">
      <header className="dtp-head">
        <b>Fix login redirect</b>
        <span className="dtp-branch">fix/login</span>
        {grant && (frame === "device-agent-permission-granted" || permissionFrame) ? <AgentDeviceChip grant={grant} onOpen={() => {}} /> : null}
        {status === "waiting" ? <span className="dtp-status dtp-wait"><span className="dtp-dot" aria-hidden />Waiting for you</span> : null}
        {status === "running" ? <span className="dtp-status"><Loader2 size={12} className="spin" aria-hidden />Running</span> : null}
      </header>
      <div className="dtp-body">
        <p className="dtp-you">{permissionFrame || frame === "device-agent-permission-lead" || frame === "device-agent-permission-granted" ? "Open the sign-in screen on the iPhone simulator and check that the keyboard does not cover the button." : "Open the sign-in screen on the iPhone simulator."}</p>
        {permissionFrame ? (
          request ? <AgentPermissionCard request={request} onAnswer={(decision) => void answer(decision)} planned={planned} busy={busy} /> : grant ? (
            <GrantedSteps device={device.name} />
          ) : (
            <p className="dtp-note">No device request is waiting.</p>
          )
        ) : frame === "device-agent-permission-lead" ? (
          <>
            <div className="dtp-steps">
              <p className="dtp-step"><Shield size={13} aria-hidden /><span>Lead allowed <b>{device.name}</b></span><span className="dtp-t3">for this thread</span><span className="dtp-sep" aria-hidden>·</span><span className="dtp-t3">Autopilot Full</span><span className="dtp-sep" aria-hidden>·</span><span className="dtp-t3">Agent access is on</span></p>
              <p className="dtp-step"><Smartphone size={13} aria-hidden /><span>Opened</span><span className="dtp-t2">{`${device.name} · ${device.platform === "ios" ? "iOS" : "Android"} ${device.version}`}</span></p>
            </div>
          </>
        ) : frame === "device-agent-permission-granted" ? (
          <>
            <GrantedSteps device={device.name} />
            <p className="dtp-say">The keyboard covers the Sign in button on this screen size. I will scroll the form up when the keyboard opens.</p>
          </>
        ) : frame === "device-agent-permission-revoked" ? (
          <>
            <div className="dtp-steps">
              <p className="dtp-step"><Smartphone size={13} aria-hidden /><span>Opened</span><span className="dtp-t2">{device.name}</span></p>
              <p className="dtp-step dtp-failed"><X size={13} aria-hidden /><span className="dtp-t2">device_screenshot</span><span className="dtp-t3">Access to devices was turned off</span></p>
            </div>
            <p className="dtp-say">I lost access to the device, so I cannot take a screenshot. Turn on Agent access in the Devices tab ⋯ › Agent access if you want me to continue.</p>
          </>
        ) : frame === "device-agent-off" ? (
          <>
            <div className="dtp-steps">
              <p className="dtp-step dtp-failed"><X size={13} aria-hidden /><span className="dtp-t2">device_open</span><span className="dtp-t3">Agent access is off</span></p>
            </div>
            <p className="dtp-say">Devices are off for agents, so I cannot open the simulator. Turn on Agent access in the Devices tab ⋯ › Agent access, or open the device yourself and I will read screenshots you attach.</p>
          </>
        ) : null}
        {alert ? <p className="dtp-error" role="alert">{alert}</p> : null}
        <p className="dtp-note dtp-device-note">{`${device.name} · ${stateLabel(device.state)}`}</p>
      </div>
      <input className="dtp-composer" aria-label="Thread reply" readOnly placeholder={permissionFrame ? "Type a reply to decline with feedback" : "Ask anything. @ files, $ skills, / commands"} />
    </div>
  );
}

function GrantedSteps({ device }: { device: string }) {
  return (
    <div className="dtp-steps">
      <p className="dtp-step"><Smartphone size={13} aria-hidden /><span>Opened</span><span className="dtp-t2">{`${device} · iOS 18.2`}</span></p>
      <p className="dtp-step"><Circle size={11} aria-hidden /><span>Took a screenshot of the device</span></p>
      <p className="dtp-step"><Circle size={11} aria-hidden /><span>Tapped</span><span className="dtp-t2">Email</span></p>
    </div>
  );
}
