import { Apple, ArrowLeft, Check, Loader2, Smartphone } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { useWaited } from "../../../lib/motion";
import { useAsync } from "../../../lib/useAsync";
import { NativeButton } from "../../../ui/native";
import { devicesApi, useApiVersion } from "../api";
import type { Device, DeviceToolRow, Platform, PlatformStatus } from "../contract";
import { plain } from "../model";
import { devicesPlannedApi, usePlannedApiVersion, type DeviceTool } from "../planned";
import { AgentAccessSetting } from "../agent/AgentDevice";
import { useAgentAccess } from "../agent/useAgentAccess";
import { ToolRow, ToolStepsView } from "./ToolRow";

type Step = 1 | 2 | 3 | "done";

const AGENT_DEVICE_ID = "agent-device";
/** The pin this build installs. The service sends it once installed; the install note names it before that. */
const AGENT_DEVICE_VERSION = "0.21.44";
const AGENT_DEVICE_OWN_FOLDER = "in Orbyn’s own folder";
const AGENT_DEVICE_MISSING_NOTE = "Installs into Orbyn’s own folder";
const AGENT_DEVICE_INSTALL_NOTE = `Install downloads agent-device ${AGENT_DEVICE_VERSION} from the npm registry, checks it against a pinned hash, and unpacks it into Orbyn’s own folder. Nothing is run and nothing is added to your PATH.`;
const PERSON_REQUIRED_MESSAGE = "This action needs the person at the desktop app.";

/** The service's row, as the row component draws it. A failed read keeps the service's own note. */
const agentTool = (row: DeviceToolRow): DeviceTool => {
  const version = row.version ?? AGENT_DEVICE_VERSION;
  return {
    id: row.id,
    name: row.name,
    required: false,
    state: row.state,
    version: row.state === "ready" ? version : row.version ?? null,
    latest: null,
    note: row.state === "ready"
      ? `Version ${version} · ${AGENT_DEVICE_OWN_FOLDER}`
      : row.state === "failed" ? row.note ?? "" : AGENT_DEVICE_MISSING_NOTE,
  };
};

/** The platform tools the service itself inspects, by platform: GET /api/devices/tools carries one required row for each. */
const SERVICE_PLATFORM_TOOLS: Record<Platform, readonly string[]> = { android: ["adb", "emulator"], ios: ["xcrun"] };
const MISSING_TOOL_NOTE = "Not found on this computer. Orbyn installs no toolchain: use the vendor’s own installer, then Check again.";

/** A platform tool row of the service, as the row component draws it. The service sends no vendor steps, so none are offered. */
const platformTool = (row: DeviceToolRow): DeviceTool => ({
  id: row.id,
  name: row.name,
  required: true,
  state: row.state,
  version: row.version ?? null,
  latest: null,
  note: row.state === "ready" ? (row.version ? `Version ${row.version}` : "Found on this computer") : row.state === "failed" ? row.note ?? "" : MISSING_TOOL_NOTE,
});

const STEPS: { step: 1 | 2 | 3; label: string }[] = [
  { step: 1, label: "Platform" },
  { step: 2, label: "Tools" },
  { step: 3, label: "Agent access" },
];

const macHost = () => typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.userAgent);

/**
 * The setup hub (H21): Platform, Tools, Agent access, then a short ready summary. Orbyn installs no toolchain: the
 * vendor's steps are shown and Check again re-reads. The one install is agent-device: its row and state come from
 * GET /api/devices/tools and the button sends the one Person-class POST. The platform tool rows fall back to the same
 * route when the typed Planned client does not answer, and the access step reads and writes the agent-access routes
 * (H27). Auto-opened when the service reports no available platform; reachable later from the device tab menu.
 */
export function SetupHub({ platforms, deviceToOpen, initialStep = 1, initialPlatform, initialInstall = null, host, onOpen, onClose }: {
  platforms: readonly PlatformStatus[];
  deviceToOpen: Device | null;
  initialStep?: Step;
  initialPlatform?: Platform;
  /** The preview install frame; production and tests start from nothing. */
  initialInstall?: { state: "installing" | "failed"; error?: string } | null;
  /** The preview can draw the Windows frame on a Mac; production reads the host. */
  host?: "mac" | "other";
  onOpen(deviceId: string | null): void;
  onClose(): void;
}) {
  const seenApi = useApiVersion();
  const mac = host ? host === "mac" : macHost();
  const [step, setStep] = useState<Step>(initialStep);
  const [platform, setPlatform] = useState<Platform | null>(initialPlatform ?? (mac ? "ios" : "android"));
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState("");
  const [installing, setInstalling] = useState(initialInstall?.state === "installing");
  const [installFailed, setInstallFailed] = useState(initialInstall?.state === "failed");
  const [installError, setInstallError] = useState(initialInstall?.state === "failed" ? initialInstall.error ?? "" : "");
  const [openSteps, setOpenSteps] = useState<ReadonlySet<string>>(new Set());
  const rootRef = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const prevStep = useRef<Step>(step);
  // One click, one write: the state disables the button, and this ref also stops a second click in the same tick.
  const writingInstall = useRef(false);
  const seen = usePlannedApiVersion();
  const read = useAsync(`device-setup:${seen}:${platform ?? "none"}`, (signal) => (platform ? devicesPlannedApi().tools(platform, signal) : Promise.resolve(null)));
  // The service's own tool rows. Only the optional agent-device row is taken from this read; the platform rows and
  // their vendor steps stay the Planned sample. Check again, and a successful install, re-read it.
  const live = useAsync(`device-tools:${seenApi}`, (signal) => devicesApi().tools(signal));
  const tools = read.status === "ready" ? read.data : null;
  // The platform's own tool rows: the typed Planned client's when it answers, otherwise the service's own (GET /api/devices/tools),
  // so a service that answers the real route is never held at "Planned" and Continue follows what is really installed.
  const serviceRows = platform && live.status === "ready"
    ? SERVICE_PLATFORM_TOOLS[platform].flatMap((id) => live.data.tools.filter((row) => row.id === id).map(platformTool))
    : [];
  const fromService = tools === null && platform !== null && serviceRows.length === SERVICE_PLATFORM_TOOLS[platform].length;
  const loading = read.status === "loading" || (read.status === "ready" && tools === null && live.status === "loading");
  const waited = useWaited(loading);
  const failed = read.status === "error" ? plain(read.error.message, 200) : "";
  const planned = read.status === "ready" && tools === null && !fromService && live.status !== "loading";
  const status = platform ? platforms.find((one) => one.platform === platform) : undefined;
  const platformMessage = status?.available === false ? plain(status.message, 200) : "";
  const ios = mac;
  const firstPlatform = useRef(platform);
  useEffect(() => {
    if (firstPlatform.current === platform) return;
    // A request in flight keeps the one busy state across the switch; the preview has no request, so it can reset.
    if (!writingInstall.current) setInstalling(false);
    setInstallFailed(false);
    setInstallError("");
    setCheckError("");
    setOpenSteps(new Set());
  }, [platform]);

  const plannedTools = tools?.tools ?? (fromService ? serviceRows : []);
  const wireAgent = live.status === "ready" ? live.data.tools.find((row) => row.id === AGENT_DEVICE_ID) ?? null : null;
  const agentRow = wireAgent ? agentTool(wireAgent) : plannedTools.find((tool) => tool.id === AGENT_DEVICE_ID) ?? null;
  // The optional row is always last, on both platforms.
  const listed = [...plannedTools.filter((tool) => tool.id !== AGENT_DEVICE_ID), ...(agentRow ? [agentRow] : [])];
  const required = listed.filter((tool) => tool.required);
  const requiredReady = required.length > 0 && required.every((tool) => tool.state === "ready");
  const readyCount = listed.filter((tool) => tool.state === "ready").length;
  const optional = listed.some((tool) => !tool.required);
  const agentState = agentRow?.state ?? null;
  const canContinue = platform !== null && requiredReady && !loading && !planned && !failed;

  useEffect(() => {
    if (agentState === "missing" || agentState === null) return;
    setInstallError("");
    setInstallFailed(false);
  }, [agentState]);

  const checkAgain = async () => {
    if (!platform || checking) return;
    setChecking(true);
    setCheckError("");
    const reread = live.reloadNow();
    try {
      const answer = await devicesPlannedApi().check(platform);
      if (answer === null) { if (!fromService) setCheckError("Tool checks aren’t available on this service yet."); }
      else read.setData(answer);
    } catch (error) {
      setCheckError(error instanceof Error ? plain(error.message, 200) : "Couldn’t check the tools.");
    } finally {
      await reread;
      setChecking(false);
    }
  };

  const installAgent = async () => {
    if (writingInstall.current) return;
    writingInstall.current = true;
    setInstalling(true);
    setInstallError("");
    setInstallFailed(false);
    try {
      const answer = await devicesApi().installAgentDevice();
      if (answer.state === "done") {
        // Read the row back rather than assuming the version directory is now ready.
        await live.reload();
      } else {
        setInstallFailed(true);
        setInstallError(answer.error ?? "");
      }
    } catch (error) {
      if (error instanceof ApiFailure) {
        const person = error.code === "person_required" || error.code === "desktop_required";
        const said = error.message.trim();
        // `failureFrom`'s placeholder means the refusal carried no sentence of its own.
        const blank = said === "" || said === `The server answered ${error.status}.`;
        setInstallError(blank ? (person ? PERSON_REQUIRED_MESSAGE : "The install failed.") : said);
      } else {
        setInstallError("The install failed.");
      }
    } finally {
      writingInstall.current = false;
      setInstalling(false);
    }
  };

  useEffect(() => {
    if (prevStep.current === step) return;
    prevStep.current = step;
    const active = document.activeElement;
    if (active === null || active === document.body || (rootRef.current?.contains(active) ?? false)) {
      titleRef.current?.focus();
    }
  }, [step]);

  const chooseStep = (next: 1 | 2 | 3) => {
    if (step === "done" || next > step) return;
    setStep(next);
  };

  if (step === "done") {
    const summary = platform === "ios" ? "iOS Simulator is set up on this Mac." : platform === "android" ? "Android Emulator is set up on this computer." : "Devices are set up.";
    return (
      <div ref={rootRef} className="dev-setup">
        <Stepper step={step} onStep={chooseStep} />
        <section className="dev-setup-body" aria-label="Devices are ready">
          <h3 ref={titleRef} tabIndex={-1} className="dev-setup-title">Devices are ready</h3>
          <p className="dev-note">{summary}</p>
          <ul className="dev-tool-list">
            {listed.filter((tool) => tool.required).map((tool) => <ToolRow key={tool.id} tool={tool} />)}
          </ul>
          <AccessSummary onChange={() => setStep(3)} />
          <div className="dev-setup-actions">
            <NativeButton onClick={() => onOpen(deviceToOpen?.id ?? null)}>{deviceToOpen ? `Open ${plain(deviceToOpen.name, 40)}` : "Open Devices"}</NativeButton>
          </div>
        </section>
      </div>
    );
  }

  return (
    <div ref={rootRef} className="dev-setup">
      <Stepper step={step} onStep={chooseStep} />
      {step === 1 ? (
        <section className="dev-setup-body" aria-label="Choose a platform">
          <h3 ref={titleRef} tabIndex={-1} className="dev-setup-title">Choose a platform</h3>
          <p className="dev-note">Devices run on the computer that runs Orbyn’s service, {mac ? "this Mac" : "this computer"}. You can add the other platform later.</p>
          <div className="dev-platform-cards" role="radiogroup" aria-label="Platform">
            <button type="button" role="radio" aria-checked={platform === "ios"} className="dev-platform" disabled={!ios} onClick={() => setPlatform("ios")}>
              <Apple size={20} strokeWidth={1.5} aria-hidden />
              <span className="dev-platform-name">iOS Simulator</span>
              <span className="dev-platform-desc">iPhone and iPad simulators from Xcode. Needs a Mac.</span>
              <span className="dev-platform-state">{ios ? (platform === "ios" ? "Available on this Mac" : "Available") : "Needs a Mac with Xcode. This computer runs Windows."}</span>
            </button>
            <button type="button" role="radio" aria-checked={platform === "android"} className="dev-platform" onClick={() => setPlatform("android")}>
              <Smartphone size={20} strokeWidth={1.5} aria-hidden />
              <span className="dev-platform-name">Android Emulator</span>
              <span className="dev-platform-desc">Pixel and other virtual devices from the Android SDK.</span>
              <span className="dev-platform-state">Available</span>
            </button>
          </div>
          {!ios && platform === "ios" ? <p className="dev-note">iOS needs a Mac with Xcode. Android stays available on this computer.</p> : null}
          <div className="dev-setup-actions">
            <NativeButton variant="primary" disabled={platform === null || (platform === "ios" && !ios)} onClick={() => setStep(2)}>Continue</NativeButton>
          </div>
        </section>
      ) : null}

      {step === 2 && platform ? (
        <section className="dev-setup-body" aria-label={`Tools for the ${platform === "ios" ? "iOS Simulator" : "Android Emulator"}`}>
          <div className="dev-setup-head">
            <div>
              <h3 ref={titleRef} tabIndex={-1} className="dev-setup-title">Tools for the {platform === "ios" ? "iOS Simulator" : "Android Emulator"}</h3>
              <p className="dev-note">Orbyn checks what is installed. Required tools must be ready before a device can start.</p>
            </div>
            <NativeButton size="sm" variant="ghost" onClick={() => void checkAgain()} disabled={checking || installing}>{checking ? "Checking…" : "Check again"}</NativeButton>
          </div>
          {platformMessage ? <p className="dev-setup-message">{platformMessage}</p> : null}
          {loading ? <p className="dev-note" role="status">{waited ? <Loader2 size={14} strokeWidth={1.5} className="spin" aria-hidden /> : null} Checking the tools…</p> : null}
          {planned ? (
            <p className="dev-planned-line" role="status"><span>Tool checks aren’t available on this service yet.</span></p>
          ) : null}
          {failed ? <p className="field-error" role="alert">{failed}</p> : null}
          {checkError ? <p className="field-error" role="alert">{checkError}</p> : null}
          {listed.length > 0 ? (
            <>
              <ul className="dev-tool-list" aria-label="Tools">
                {listed.map((tool) => {
                  const isAgent = tool.id === AGENT_DEVICE_ID;
                  const shown = isAgent && installing ? { ...tool, state: "installing" as const } : tool;
                  const showInstallNote = isAgent && (installing || installFailed || tool.state === "missing");
                  return (
                    <ToolRow
                      key={tool.id}
                      tool={shown}
                      under={isAgent && (showInstallNote || installError) ? (
                        <>
                          {showInstallNote ? <p className="dev-note">{AGENT_DEVICE_INSTALL_NOTE}</p> : null}
                          {installError ? <p className="field-error" role="alert">{installError}</p> : null}
                        </>
                      ) : undefined}
                    >
                      {!isAgent && tool.state !== "ready" && tool.steps ? (
                        <NativeButton size="sm" variant="ghost" onClick={() => setOpenSteps((held) => { const next = new Set(held); if (next.has(tool.id)) next.delete(tool.id); else next.add(tool.id); return next; })}>{openSteps.has(tool.id) ? "Hide steps" : "Show steps"}</NativeButton>
                      ) : null}
                      {isAgent && tool.state !== "ready" && tool.state !== "failed" ? (
                        <NativeButton size="sm" busy={installing} disabled={installing} onClick={() => void installAgent()}>
                          {installing ? "Installing…" : installFailed ? "Try again" : "Install"}
                        </NativeButton>
                      ) : null}
                    </ToolRow>
                  );
                })}
              </ul>
              {listed.filter((tool) => tool.id !== AGENT_DEVICE_ID && openSteps.has(tool.id)).map((tool) => <ToolStepsView key={tool.id} tool={tool} />)}
              {tools || fromService ? <p className="dev-note" role="status">{readyCount} of {listed.length} ready{optional ? " · agent-device is optional" : ""}</p> : null}
            </>
          ) : null}
          <div className="dev-setup-actions">
            <NativeButton variant="ghost" icon={<ArrowLeft size={14} strokeWidth={1.5} aria-hidden />} onClick={() => setStep(1)}>Back</NativeButton>
            <NativeButton variant="primary" disabled={!canContinue} onClick={() => setStep(3)}>Continue</NativeButton>
          </div>
        </section>
      ) : null}

      {step === 3 ? (
        <section className="dev-setup-body" aria-label="Agent access">
          <h3 ref={titleRef} tabIndex={-1} className="dev-setup-title">Agent access</h3>
          <p className="dev-note">Allow agents to open and interact with devices. Off by default.</p>
          <AgentAccessSetting />
          <div className="dev-setup-actions">
            <NativeButton variant="ghost" icon={<ArrowLeft size={14} strokeWidth={1.5} aria-hidden />} onClick={() => setStep(2)}>Back</NativeButton>
            <NativeButton variant="primary" onClick={() => setStep("done")} icon={<Check size={14} strokeWidth={1.5} aria-hidden />}>Finish</NativeButton>
          </div>
        </section>
      ) : null}
      <div className="dev-setup-foot">
        <NativeButton size="sm" variant="ghost" onClick={onClose}>Back to devices</NativeButton>
      </div>
    </div>
  );
}

/** The done page's one line, read fresh from the service when the page opens. */
function AccessSummary({ onChange }: { onChange(): void }) {
  const read = useAgentAccess("summary");
  const data = read.status === "ready" ? read.data : null;
  const line = data === null ? "Reading…" : data.planned ? "Not available on this service yet; it stays off." : data.state.enabled ? "On. Agents can use devices when a run asks." : "Off. Agents cannot use devices.";
  return (
    <div className="dev-access-summary">
      <b>Agent access</b>
      <span className="dev-note">{line}</span>
      <NativeButton size="sm" variant="ghost" onClick={onChange}>Change</NativeButton>
    </div>
  );
}

function Stepper({ step, onStep }: { step: Step; onStep(next: 1 | 2 | 3): void }) {
  return (
    <ol className="dev-steps" aria-label="Device setup steps">
      {STEPS.map(({ step: at, label }) => {
        const current = step === at || (step === "done" && at === 3);
        const done = step === "done" || (typeof step === "number" && at < step);
        return (
          <li key={at} className="dev-step" data-current={current || undefined} data-done={done || undefined}>
            <button type="button" className="dev-step-button" aria-current={current ? "step" : undefined} disabled={step === "done" || at > step} onClick={() => onStep(at)}>
              <span className="dev-step-no">{done ? <Check size={12} strokeWidth={1.5} aria-hidden /> : at}</span>
              <span>{label}</span>
            </button>
          </li>
        );
      })}
    </ol>
  );
}
