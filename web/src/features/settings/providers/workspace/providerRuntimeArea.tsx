/** Settings → Providers → Runtime: readiness steps, role capabilities, runtime facts and the repair state (frames provider-deepseek, provider-deepseek-repair, provider-antigravity, provider-unknown, provider-narrow). */
import { CopyCommand } from "../../../../ui/controls";
import { NativeButton } from "../../../../ui/native";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import {
  STEP_LABELS, authText, displayedActions, formatProbeTime, readinessStagePlan, relativeFrom, shortenHome, stageOf,
  type MatrixEntry, type ReadinessRecord, type StatusTone,
} from "./providerWorkspaceData";
import { Callout, Facts, ReadinessSteps, RoleCapabilities, SummaryStrip, TonePill } from "./providerReadinessUi";
import { UpdateAction } from "../ProviderParts";

export interface RuntimeCallbacks {
  onRecheck(): void;
  onRefreshModels(): void;
  onSignIn(): void;
  onLocate(): void;
  onRepair(): void;
  onCopyDiagnostics(): void;
  onAddProvider(): void;
  onOpenStates(): void;
  onOpenShared(): void;
  onRemoveAdapter(): void;
}

export interface RuntimeAreaProps extends RuntimeCallbacks {
  engine: EngineStatus;
  record: ReadinessRecord | null;
  models: EngineModels | null;
  matrix: MatrixEntry | null;
  checking: boolean;
  error: string | null;
  offline: boolean;
  limited: boolean;
  status: { label: string; tone: StatusTone; failing?: string };
}

function runtimeSourceText(record: ReadinessRecord): string {
  if (record.runtime.source === "bundled") return "Orbyn package (bundled)";
  if (record.runtime.source === "external") return "External executable";
  return "Unknown";
}

function evidenceText(record: ReadinessRecord): string {
  switch (record.evidence) {
    case "live": return "Live probe";
    case "cached": return "Cached answer";
    case "fixture": return "Fixture";
    case "unverified": return "Unverified";
  }
}

function failingLabel(record: ReadinessRecord): string | null {
  const first = record.first_failing_step;
  if (!first) return null;
  const stage = stageOf(record, first);
  return `${STEP_LABELS[first]}${stage?.status === "unknown" ? " (not verified)" : ""}`;
}

/** The bundled runtime cannot start: Repair Orbyn, never an external installer or PATH runtime. */
function RepairView({ engine, record, models, callbacks }: {
  engine: EngineStatus; record: ReadinessRecord; models: EngineModels | null; callbacks: RuntimeCallbacks;
}) {
  const failing = failingLabel(record);
  return (
    <>
      <SummaryStrip>
        <span>Last good probe <b>{record.last_good_at ? formatProbeTime(record.last_good_at) : "None recorded"}</b></span>
        <span>Last attempt <b>{formatProbeTime(record.probed_at)}</b></span>
        {failing ? <span>Failing at <b>{failing}</b></span> : null}
        <span>Evidence <b>{evidenceText(record)}</b></span>
      </SummaryStrip>
      <h3 className="pw-h">Readiness</h3>
      <ReadinessSteps engine={engine} record={record} models={models} />
      <Callout
        title="DeepSeek Harness can’t start a session"
        tone="alert"
        role="alert"
        actions={<>
          <NativeButton size="sm" variant="primary" onClick={callbacks.onRepair}>Repair Orbyn</NativeButton>
          <NativeButton size="sm" onClick={callbacks.onCopyDiagnostics}>Copy diagnostics</NativeButton>
          <NativeButton size="sm" onClick={callbacks.onRecheck}>Recheck</NativeButton>
        </>}
      >
        <p>The bundled runtime needs repair. Your drafts, sessions and Orbyn profile are kept. Other providers stay available for Chat, Chief of Staff and Crew.</p>
      </Callout>
      <h3 className="pw-h">What Repair Orbyn does</h3>
      <ul className="pw-key-list">
        <li>Restores the signed Orbyn runtime and validates its manifest before activation.</li>
        <li>Keeps the Orbyn-owned ACP profile, saved sessions and unsent drafts.</li>
        <li>Never runs an external installer, searches PATH, or falls back to a global DeepSeek CLI.</li>
        <li>Leaves external installations and user data untouched.</li>
        <li>Uses the app update or reinstall surface; this screen never runs an installer itself.</li>
      </ul>
      <Callout
        title="Repair only. No Locate executable."
        actions={<>
          <NativeButton size="sm" onClick={callbacks.onOpenStates}>Readiness states</NativeButton>
          <NativeButton size="sm" onClick={callbacks.onOpenShared}>Shared readiness record</NativeButton>
        </>}
      >
        <p>
          DeepSeek Harness is bundled, so path picking is not offered. A missing or altered runtime is an Orbyn repair,
          not an engine installation. Other providers stay available while it is repaired.
        </p>
      </Callout>
    </>
  );
}

/** The truthful limited adapter: declared rows only, no controls it does not declare, no cost or usage claims. */
function LimitedRuntime({ engine, record, matrix, callbacks }: {
  engine: EngineStatus; record: ReadinessRecord; matrix: MatrixEntry | null; callbacks: RuntimeCallbacks;
}) {
  const ready = !record.first_failing_step;
  const caps = record.role_capabilities;
  const hasReasoning = matrix !== null && matrix.reasoning.kind !== "none" && (matrix.reasoning.values?.length ?? 0) > 0;
  const declaredReadback = matrix === null ? "Unknown" : matrix.readback === "none" ? "None" : matrix.readback === "unconfirmed" ? "Unconfirmed" : hasReasoning ? "Confirmed" : "None";
  const billing = matrix === null ? "Unknown" : matrix.billing === "unknown" ? "Unknown" : matrix.billing === "subscription" ? "Subscription" : matrix.billing === "api_key" ? "API key" : matrix.billing === "cloud_account" ? "Cloud account" : "Free tier";
  const rolePill = (on: boolean) => on
    ? <TonePill tone={ready ? "good" : "wait"} label={ready ? "Declared" : "Declared · not verified"} />
    : <TonePill tone="muted" label="Unavailable" />;
  return (
    <>
      <SummaryStrip>
        <span>Tested version <b>{matrix?.tested_version ?? "none"}</b></span>
        <span>Declaration <b>ACP handshake + declared capabilities</b></span>
        <span>Last probe <b>{formatProbeTime(record.probed_at)}</b></span>
      </SummaryStrip>
      <h3 className="pw-h">Readiness</h3>
      <ReadinessSteps engine={engine} record={record} models={null} />
      <h3 className="pw-h">Declared capabilities</h3>
      <div className="pw-caps" role="group" aria-label={`Declared capabilities for ${engine.name}`}>
        <div className="pw-cap"><small>Follow-up</small><b>{rolePill(caps.follow_up)}</b></div>
        <div className="pw-cap"><small>Steer</small><b>{rolePill(caps.steer)}</b></div>
        <div className="pw-cap"><small>Stop</small><b>{rolePill(caps.stop)}</b></div>
        <div className="pw-cap"><small>Resume</small><b>{rolePill(caps.resume)}</b></div>
        <div className="pw-cap"><small>Skills</small><b>{rolePill(caps.skills)}</b></div>
        <div className="pw-cap"><small>Readback</small><b><TonePill tone={declaredReadback === "Confirmed" ? "good" : declaredReadback === "Unconfirmed" ? "wait" : "muted"} label={declaredReadback} /></b></div>
        <div className="pw-cap"><small>Billing mode</small><b><TonePill tone={billing === "Unknown" ? "muted" : "good"} label={billing} /></b></div>
        <div className="pw-cap"><small>Usage</small><b><TonePill tone="muted" label="Unavailable" /></b></div>
      </div>
      <Callout title="What Orbyn hides for this adapter">
        <p>
          No provider-native reasoning controls are declared for this adapter, so effort, variant and service tier stay hidden.
          There is no model list, so Refresh models is not shown. There is no native login, so Sign in is not shown.
          Locate executable and Recheck remain because the adapter is external.
        </p>
      </Callout>
      <Callout title="No cost or usage claims" tone="warn">
        <p>
          Billing mode is {billing === "Unknown" ? "unknown" : billing}, so Orbyn shows no cost estimates and no rate card.
          Token counts are Unavailable, not zero. A provider with no such route says so rather than rendering a blank row.
        </p>
      </Callout>
      <h3 className="pw-h">Adapter</h3>
      <Facts items={[
        ["Adapter", engine.name === engine.id ? engine.id : `${engine.name} ${engine.version ?? ""}`.trim()],
        ["Protocol", engine.tier === "acp" ? "ACP" : engine.tier],
        ["Provider", "Custom / untested"],
        ["Executable", record.runtime.path ? `${shortenHome(record.runtime.path)} · chosen by you` : "Not reported"],
        ["Execution host", record.host === "local" ? "Local service · this Mac" : record.host],
        ["Last probe", `${formatProbeTime(record.probed_at)}${relativeFrom(record.probed_at) ? ` · ${relativeFrom(record.probed_at)}` : ""}`],
      ]} />
      <Callout
        title="No paid traffic during discovery"
        actions={<>
          <NativeButton size="sm" onClick={callbacks.onRecheck}>Recheck</NativeButton>
          <NativeButton size="sm" onClick={callbacks.onLocate}>Locate executable</NativeButton>
          <NativeButton size="sm" variant="ghost" onClick={callbacks.onRemoveAdapter}>Remove adapter</NativeButton>
        </>}
      >
        <p>
          Declared capabilities are not verified ones. Role fit is shown only for capabilities Orbyn has observed on this version;
          the unsupported roles and controls stay visible so the limitation is truthful.
        </p>
      </Callout>
    </>
  );
}

export function RuntimeArea(props: RuntimeAreaProps) {
  const { engine, record, models, matrix, checking, error, offline, limited, status, ...callbacks } = props;
  const repair = record !== null && record.runtime.source === "bundled"
    && (record.first_failing_step === "runtime_installed" || record.first_failing_step === "runtime_reachable");
  if (repair && record) return <RepairView engine={engine} record={record} models={models} callbacks={callbacks} />;
  if (record && limited) return <LimitedRuntime engine={engine} record={record} matrix={matrix} callbacks={callbacks} />;

  const ready = record !== null && !record.first_failing_step;
  const failing = record ? failingLabel(record) : null;
  const actions = record ? displayedActions(record, engine, limited) : ["recheck" as const];
  const failingStage = record && record.first_failing_step ? stageOf(record, record.first_failing_step) : null;
  const sessionUnverified = record !== null && record.first_failing_step === "session_startable"
    && readinessStagePlan(record).slice(0, 4).every((stage) => stage.status === "ready")
    && failingStage?.status === "unknown";

  return (
    <>
      {record ? (
        <SummaryStrip>
          <span>Last probe <b>{formatProbeTime(record.probed_at)}</b>{relativeFrom(record.probed_at) ? ` · ${relativeFrom(record.probed_at)}` : ""}</span>
          <span>Runtime source <b>{runtimeSourceText(record)}</b></span>
          {record.runtime.path ? <span>Executable <b>{shortenHome(record.runtime.path)}</b></span> : null}
          {failing ? <span>Failing at <b>{failing}</b></span> : null}
          <span>Evidence <b>{evidenceText(record)}</b></span>
        </SummaryStrip>
      ) : null}
      <h3 className="pw-h">Readiness</h3>
      {record ? (
        <ReadinessSteps engine={engine} record={record} models={models} />
      ) : error ? (
        <Callout title="Readiness couldn’t be read" tone="alert" role="alert" actions={<NativeButton size="sm" onClick={callbacks.onRecheck}>Recheck</NativeButton>}>
          <p>{error}</p>
        </Callout>
      ) : (
        <p className="pw-muted" role="status">Reading readiness…</p>
      )}
      {checking && record ? <p className="pw-muted" role="status">Checking again…</p> : null}
      {offline && record ? <p className="pw-muted">Offline · showing the last known result from {formatProbeTime(record.probed_at)}.</p> : null}
      {record && status.label === "Installed · not usable" ? (
        <Callout
          title="Installed does not mean usable"
          tone="warn"
          actions={<>
            {actions.filter((action) => action !== "recheck").map((action) => {
              if (action === "sign_in") return <NativeButton key={action} size="sm" variant="primary" onClick={callbacks.onSignIn}>Sign in</NativeButton>;
              if (action === "locate_executable") return <NativeButton key={action} size="sm" onClick={callbacks.onLocate}>Locate executable</NativeButton>;
              if (action === "refresh_models") return <NativeButton key={action} size="sm" onClick={callbacks.onRefreshModels}>Refresh models</NativeButton>;
              if (action === "repair") return <NativeButton key={action} size="sm" variant="primary" onClick={callbacks.onRepair}>Repair Orbyn</NativeButton>;
              return null;
            })}
          </>}
        >
          <p>
            {engine.name} is installed{failingStage?.detail ? `, but ${failingStage.detail.replace(/\.$/, "")}` : ", but it is not ready to start a session."}
            {" "}Installed, reachable, authenticated, model available and able to start a session are separate steps.
          </p>
        </Callout>
      ) : null}
      {sessionUnverified ? (
        <Callout title="Able to start a session is not verified yet">
          <p>
            The model list is known, so chat can be offered, but no session start has been observed since the last probe.
            The last step stays unverified until a session starts; it is not an installed-but-unusable failure.
          </p>
        </Callout>
      ) : null}
      <h3 className="pw-h">Role capabilities</h3>
      <RoleCapabilities engine={engine} record={record} ready={ready} limited={limited} />
      <Callout title="One capability at a time">
        <p>
          A working chat model can still be unsuitable for a role. Each capability above is listed separately; a role is only
          offered a capability Orbyn confirmed for this runtime, version and host.
        </p>
      </Callout>
      <h3 className="pw-h">Runtime</h3>
      <Facts items={[
        ["Version", engine.version ?? record?.runtime.version ?? "Unknown"],
        ["Execution host", record ? (record.host === "local" ? "Local service · this Mac" : record.host) : "Local service · this Mac"],
        ["Profile", engine.instance_of ? (record?.profile ?? engine.id) : record?.runtime.source === "bundled" ? "Orbyn-owned ACP profile, preserved across upgrades" : "Default profile"],
        ["Runtime source", record ? runtimeSourceText(record) : "Not read yet"],
        ["Last probe", record ? `${formatProbeTime(record.probed_at)}${relativeFrom(record.probed_at) ? ` · ${relativeFrom(record.probed_at)}` : ""} · ${evidenceText(record)}` : "Not read yet"],
        ["Last good probe", record ? (record.last_good_at ? `${formatProbeTime(record.last_good_at)}${relativeFrom(record.last_good_at) ? ` · ${relativeFrom(record.last_good_at)}` : ""}` : "None recorded (set only by a live probe with no failed stage)") : "Not read yet"],
        ["Auth", authText(engine, record)],
        ...(record?.runtime.path ? [["Executable", shortenHome(record.runtime.path)] as const] : []),
      ]} />
      {engine.sign_in_command ? (
        <div className="pw-row-actions">
          <CopyCommand command={engine.sign_in_command} label="Copy sign-in command" />
          <span className="pw-muted">Orbyn shows the provider’s own sign-in command and never runs it.</span>
        </div>
      ) : null}
      {engine.update_command || engine.compatibility?.recommended_command ? (
        <div className="pw-row-actions">
          <span className="pw-muted">An update is applied through the installer that owns this binary; no engine is reinstalled for an authentication failure.</span>
          <UpdateAction engine={engine} />
        </div>
      ) : null}
      {record?.runtime.source === "bundled" ? (
        <Callout
          title="No Locate executable for DeepSeek Harness"
          actions={<>
            <NativeButton size="sm" onClick={callbacks.onOpenStates}>Readiness states</NativeButton>
            <NativeButton size="sm" onClick={callbacks.onRecheck}>Recheck</NativeButton>
          </>}
        >
          <p>
            The runtime resolves only from the signed Orbyn package. An external dsh on PATH, a saved path override or another app
            installation is ignored and never invoked. Existing external installations and user data stay untouched.
          </p>
        </Callout>
      ) : record?.runtime.source === "external" ? (
        <Callout
          title="External providers can pick a path"
          actions={<>
            <NativeButton size="sm" onClick={callbacks.onLocate}>Locate executable</NativeButton>
            <NativeButton size="sm" onClick={callbacks.onOpenShared}>Shared readiness record</NativeButton>
          </>}
        >
          <p>
            Locate executable is offered here because {engine.name} is external. A path override that breaks is explained with
            alternatives; Orbyn never silently changes it. A repair reinstall is not offered for an authentication failure.
          </p>
        </Callout>
      ) : null}
    </>
  );
}
