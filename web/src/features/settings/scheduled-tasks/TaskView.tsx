import { AlertTriangle, Check, ChevronLeft, CloudOff, Copy, Play, RefreshCw } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { usePendingRuns } from "./manualRuns";
import { api } from "../api";
import { serviceUrl } from "../api";
import type { EngineStatus, PermissionMode, Project, ScheduledTask, TaskRun, WebhookDelivery, WebhookEndpoint } from "../../../api/types";
import { dayStamp, tookWords, weekdayStamp } from "../../../lib/format";
import { taskCheck } from "../../../product/tasks/taskSchedule";
import { cadence, nextFiring } from "./scheduleTime";
import { AWAKE, topics, useRefreshOn } from "../../../lib/dataRefresh";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { RunDestination, ScheduleScope } from "./ScheduleScope";
import { connectionKind, useConnection, useConnectionKind } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { engineById, useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { PROVIDER_BRAND_LABELS, resolveProviderBrand } from "../../../product/ui/ProviderLogo";
import { useEngineModels } from "../../../product/state/modelStore";
import { ACCESS, MODES } from "../../../product/composer/access";
import { NativeButton, NativeSelect, StatusPill, type NativeSelectOption, type StatusPillTone } from "../../../ui/native";
import { Field } from "../../../ui/controls";
import { tabKeys } from "../../../ui/tabKeys";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { Empty, Loading } from "../../../product/ui/states";

/** Outcomes outside scheduled checks and cancellations. */
const OUTCOMES: Record<string, { label: string; tone?: "blue" | "bad"; icon?: "check" | "spin" }> = {
  queued: { label: "Queued" },
  running: { label: "Running", tone: "blue", icon: "spin" },
  completed: { label: "Completed", icon: "check" },
  failed: { label: "Failed", tone: "bad" },
  interrupted: { label: "Interrupted" },
  refused: { label: "Refused" },
};

/**
 * The service answers 202 to a request it acted on and 200 to every other it recorded. Only Failed
 * uses the failed mark; each outcome says in a tooltip what it means.
 */
const DELIVERY_STATES: Record<string, { label: string; meaning?: string; tone?: "bad" }> = {
  accepted: { label: "Accepted" },
  bad_signature: { label: "Bad signature", meaning: "The signature didn’t match. Nothing ran." },
  filtered: { label: "Filtered out", meaning: "The event didn’t match this task’s filter. Nothing ran." },
  duplicate: { label: "Duplicate", meaning: "Already received. Nothing ran twice." },
  stale: { label: "Stale", meaning: "Too old to run. Nothing ran." },
  disabled: { label: "Disabled", meaning: "The task or its webhook is off. Nothing ran." },
  skipped: { label: "Skipped", meaning: "The prerequisite was not met. Nothing ran." },
  failed: { label: "Failed", meaning: "The task could not start. Check Runs for details.", tone: "bad" },
};

const SENDER_LIMIT = 80;

function Pill({ tone, check, title, label }: { tone?: "blue" | "bad"; check?: boolean; title?: string; label: string }) {
  const pillTone: StatusPillTone = tone === "blue" ? "working" : tone === "bad" ? "failed" : check ? "done" : "idle";
  const pill = <StatusPill tone={pillTone} label={label} />;
  return title ? <span title={title}>{pill}</span> : pill;
}

function RunRow({ run, now, projects }: { run: TaskRun; now: number; projects: readonly Project[] | null }) {
  const check = taskCheck(run.outcome, run.error);
  const outcome = check ? { label: check.label, tone: check.failed ? "bad" as const : undefined, icon: undefined }
    : OUTCOMES[run.outcome] ?? { label: run.outcome };
  const started = new Date(run.started_at).getTime();
  const end = run.ended_at ? new Date(run.ended_at).getTime() : run.outcome === "running" ? now : null;
  const reason = check?.reason ?? (run.outcome === "refused" ? run.error : null);
  const neverStarted = !run.destination && !run.thread_id && (
    run.outcome === "skipped_prerequisite" || run.outcome === "prerequisite_error" || run.outcome === "cancelled"
  );
  const destProject = run.destination
    ? projects?.find((entry) => entry.id === run.destination?.project_id)?.name
    : undefined;
  return (
    <div role="row" className="set-tr">
      <span role="cell">{weekdayStamp(run.started_at)}</span>
      <span role="cell" className="t3">{end !== null && Number.isFinite(started) ? tookWords(end - started) : "—"}</span>
      <span role="cell">
        <Pill tone={outcome.tone} check={outcome.icon === "check"} label={outcome.label} />
        {reason ? <> <span className="t3 set-run-reason">· {reason}</span></> : null}
      </span>
      <span role="cell">
        {neverStarted ? <span className="t3">No run started</span> : <RunDestination destination={run.destination} projectName={destProject} />}
      </span>
      <span role="cell">
        {run.thread_id ? <NativeButton size="sm" variant="ghost" onClick={() => navigate({ name: "thread", id: run.thread_id ?? "" })}>Open thread</NativeButton> : null}
      </span>
    </div>
  );
}

/** Only the mounted tab reads again. Use reload so a failed recovery offers Retry instead of silently keeping stale history. */
function useHistoryRefresh(reload: () => Promise<void>) {
  useRefreshOn(topics(AWAKE), () => {
    if (!connectionKind(useConnection.getState())) return reload();
  });
  useEffect(() => useConnection.subscribe((next, previous) => {
    if (connectionKind(previous) && !connectionKind(next)) void reload();
  }), [reload]);
}

function Runs({ task }: { task: ScheduledTask }) {
  const runs = useAsync(`task-runs:${task.id}`, (signal) => api.taskRuns(task.id, signal), { keep: true });
  const projects = useVisibleProjects();
  useHistoryRefresh(runs.reload);
  if (runs.status === "loading") return <Loading label="Loading runs" rows={3} />;
  if (runs.status === "error") {
    return (
      <p className="banner banner-err" role="alert"><AlertTriangle size={14} aria-hidden />Couldn't load runs.
        <NativeButton size="sm" className="set-back-end" icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} onClick={runs.reload}>Retry</NativeButton></p>
    );
  }
  if (runs.data.length === 0) return <Empty title="No runs yet."><p>Runs appear here once the task has run.</p></Empty>;
  const now = Date.now();
  return (
    <>
      <div className="set-tbl-scroll">
        <div className="set-tbl task-runs-tbl" role="table" aria-label="Runs">
          <div role="row" className="set-tr h">
            <span role="columnheader">Started</span>
            <span role="columnheader">Took</span>
            <span role="columnheader">Result</span>
            <span role="columnheader">Destination</span>
            <span />
          </div>
          {runs.data.map((run) => <RunRow key={run.id} run={run} now={now} projects={projects} />)}
        </div>
      </div>
      <p className="t3 set-foot">Last 50 runs</p>
    </>
  );
}

/** What the sender claims to be, cut to 80 characters. The service only has its headers' word for it. */
const senderLine = (from: string) => `From ${from.length > SENDER_LIMIT ? `${from.slice(0, SENDER_LIMIT)}…` : from}`;

function DeliveryRow({ delivery }: { delivery: WebhookDelivery }) {
  const state = DELIVERY_STATES[delivery.status] ?? { label: delivery.status };
  const accepted = delivery.status === "accepted";
  return (
    <div role="row" className="set-tr">
      <span role="cell">{dayStamp(delivery.received_at)}</span>
      <span role="cell">{delivery.from ? <span className="t3" title="As reported by the sender">{senderLine(delivery.from)}</span> : null}</span>
      <span role="cell">
        <Pill tone={state.tone} check={accepted} title={state.meaning} label={`${accepted ? "202" : "200"} ${state.label}`} />
      </span>
      <span role="cell">
        {delivery.thread_id ? <NativeButton size="sm" variant="ghost" onClick={() => navigate({ name: "thread", id: delivery.thread_id ?? "" })}>Open thread</NativeButton> : null}
      </span>
    </div>
  );
}

function Deliveries({ task }: { task: ScheduledTask }) {
  const address = useAsync(`webhook:${task.id}`, (signal) => api.taskWebhook(task.id, signal), { keep: true });
  const deliveries = useAsync(`deliveries:${task.id}`, (signal) => api.taskDeliveries(task.id, signal), { keep: true });
  useHistoryRefresh(deliveries.reload);
  if (deliveries.status === "loading") return <Loading label="Loading deliveries" rows={3} />;
  if (deliveries.status === "error") {
    return (
      <p className="banner banner-err" role="alert"><AlertTriangle size={14} aria-hidden />Couldn't load deliveries.
        <NativeButton size="sm" className="set-back-end" icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} onClick={deliveries.reload}>Retry</NativeButton></p>
    );
  }
  if (deliveries.data.length === 0) {
    const none = task.schedule.kind !== "webhook" || (address.status === "ready" && !address.data.configured);
    return <Empty title="No deliveries yet."><p>{none ? "Create an address to receive them." : "When a service calls the address, each call shows here."}</p></Empty>;
  }
  return (
    <div className="set-tbl-scroll">
      <div className="set-tbl task-deliveries-tbl" role="table" aria-label="Deliveries">
        <div role="row" className="set-tr h">
          <span role="columnheader">Received</span><span role="columnheader">Sent by</span><span role="columnheader">Answer</span><span />
        </div>
        {deliveries.data.map((delivery) => <DeliveryRow key={delivery.id} delivery={delivery} />)}
      </div>
    </div>
  );
}

/** Copy is offered only while the address is still in hand, which is the moment it is issued. */
function CopyOnce({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  const mounted = useRef(true);
  const copiedTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      clearTimeout(copiedTimer.current);
    };
  }, []);
  const copy = async () => {
    clearTimeout(copiedTimer.current);
    try {
      await navigator.clipboard.writeText(text);
      if (!mounted.current) return;
      setCopied(true);
      copiedTimer.current = setTimeout(() => {
        copiedTimer.current = undefined;
        if (mounted.current) setCopied(false);
      }, 1500);
    } catch {
      if (mounted.current) setCopied(false);
    }
  };
  return <NativeButton size="sm" icon={copied ? <Check size={13} strokeWidth={1.5} aria-hidden /> : <Copy size={13} strokeWidth={1.5} aria-hidden />} onClick={() => void copy()}>{copied ? "Copied" : "Copy"}</NativeButton>;
}

/** Whether the address takes requests, and the one moment its full text is shown. */
function WebhookAddressRow({ task, offline }: { task: ScheduledTask; offline: boolean }) {
  const address = useAsync(`webhook:${task.id}`, (signal) => api.taskWebhook(task.id, signal), { keep: true });
  const [issued, setIssued] = useState<WebhookEndpoint | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const issue = () => {
    setError(null);
    setBusy(true);
    api.rotateTaskWebhook(task.id).then(
      (endpoint) => { setIssued(endpoint); address.reload(); },
      (failure: unknown) => setError(toFailure(failure).message),
    ).finally(() => setBusy(false));
  };
  const url = issued ? new URL(serviceUrl(issued.path), window.location.href).href : null;
  const stored = address.status === "ready" ? address.data : null;
  return (
    <>
      <p className="set-grp">Webhook</p>
      <SettingGroup>
        <SettingRow title="Webhook address" description={url ? "Copy it now. It isn’t shown again." : stored && !stored.configured ? "No webhook address yet." : "Anyone with this address can start the task. Keep it private."}>
          {url ? (
            <>
              <code className="set-path" title={url}>{url}</code>
              <CopyOnce text={url} />
            </>
          ) : (
            stored === null ? null : stored.configured ? (
              <>
                <code className="set-path">Configured · {stored.path_prefix}…</code>
                <NativeButton size="sm" busy={busy} disabled={offline} onClick={issue}>Regenerate address</NativeButton>
              </>
            ) : (
              <NativeButton size="sm" variant="primary" busy={busy} disabled={offline} onClick={issue}>Create address</NativeButton>
            )
          )}
        </SettingRow>
      </SettingGroup>
      {error || address.status === "error" ? <p className="field-error" role="alert">{error ?? "Couldn't load the webhook address."}</p> : null}
    </>
  );
}

type Tab = "runs" | "deliveries";

export type FieldNativeSelectProps = { id: string; "aria-describedby"?: string; "aria-invalid"?: boolean };

/** Forwards Field accessibility attributes onto NativeSelect's trigger button. */
export function FieldNativeSelect({
  fieldProps,
  ariaLabel,
  value,
  options,
  onChange,
}: {
  fieldProps: FieldNativeSelectProps;
  ariaLabel: string;
  value: string;
  options: readonly NativeSelectOption[];
  onChange(value: string): void;
}) {
  const describedBy = fieldProps["aria-describedby"];
  const invalid = fieldProps["aria-invalid"];
  useLayoutEffect(() => {
    const button = document.getElementById(fieldProps.id);
    if (!button) return;
    if (describedBy) button.setAttribute("aria-describedby", describedBy);
    else button.removeAttribute("aria-describedby");
    if (invalid) button.setAttribute("aria-invalid", "true");
    else button.removeAttribute("aria-invalid");
  }, [fieldProps.id, describedBy, invalid]);
  return <NativeSelect id={fieldProps.id} ariaLabel={ariaLabel} value={value} options={options} onChange={onChange} />;
}

/** A labelled select in the task dialog. */
export function TaskSelectField({ label, hint, value, options, onChange }: {
  label: string; hint?: string; value: string;
  options: readonly NativeSelectOption[];
  onChange(value: string): void;
}) {
  return <Field label={label} hint={hint}>
    {(field) => <FieldNativeSelect fieldProps={field} ariaLabel={label} value={value} options={options} onChange={onChange} />}
  </Field>;
}

const permissionLabel = (mode: string): string => ACCESS[mode as PermissionMode]?.label ?? mode;

function engineDisplayName(id: string, engines: readonly EngineStatus[] | null): string {
  const found = engineById(engines, id)?.name;
  if (found) return found;
  if (id.trim().toLowerCase() === "claude") return "Claude Code";
  const brand = resolveProviderBrand(id);
  return brand !== "custom" ? PROVIDER_BRAND_LABELS[brand] : id;
}

/** Engine, model and permission mode for a task's new threads. */
export function TaskTargetFields({ engine, model, permissionMode, engineValue, engineHint, engineOptions, onEngine, onModel, onPermission }: {
  engine: string; model: string; permissionMode: string; engineValue: string; engineHint?: string;
  engineOptions: readonly { value: string; label: string; disabled?: boolean }[];
  onEngine(value: string): void; onModel(value: string): void; onPermission(value: string): void;
}) {
  const models = useEngineModels(engine || null)?.models ?? [];
  const engines = useWorkspace((state) => state.engines.data) ?? [];
  const offered = engines.find((entry) => entry.id === engine)?.capabilities.permission_modes;
  const modes = (offered ?? MODES).filter((mode): mode is PermissionMode => mode in ACCESS);
  const modelOptions = [
    { value: "", label: "Project default" },
    ...(model && !models.some((entry) => entry.id === model) ? [{ value: model, label: model }] : []),
    ...models.map((entry) => ({ value: entry.id, label: entry.label })),
  ];
  const permissionOptions = [
    { value: "", label: "Project default" },
    ...modes.map((mode) => ({ value: mode, label: permissionLabel(mode) })),
    ...(permissionMode && !modes.includes(permissionMode as PermissionMode) ? [{ value: permissionMode, label: permissionLabel(permissionMode) }] : []),
  ];
  const changeEngine = (next: string) => {
    if (next === engine) return;
    if (model) onModel("");
    if (permissionMode) {
      const nextOffered = engines.find((entry) => entry.id === next)?.capabilities.permission_modes;
      if (nextOffered && !nextOffered.includes(permissionMode as PermissionMode)) onPermission("");
    }
    onEngine(next);
  };
  return <>
    <TaskSelectField label="Engine" hint={engineHint} value={engineValue} options={engineOptions} onChange={changeEngine} />
    <TaskSelectField label="Model" hint={models.length === 0 ? "The project default is used." : undefined} value={model} options={modelOptions} onChange={onModel} />
    <TaskSelectField label="Permission mode" value={permissionMode} options={permissionOptions} onChange={onPermission} />
  </>;
}

/** One task: its header, schedule, webhook address, and what ran and what arrived. */
export function TaskView({ task, onBack, onEdit }: { task: ScheduledTask; onBack(): void; onEdit(): void }) {
  const offline = useConnectionKind() !== null;
  const pushToast = useUi((state) => state.pushToast);
  const projects = useVisibleProjects();
  const engines = useWorkspace((state) => state.engines.data);
  const running = usePendingRuns((ids) => ids.has(task.id));
  const [tab, setTab] = useState<Tab>("runs");
  const hook = task.schedule.kind === "webhook";
  const tabs: { id: Tab; label: string }[] = hook
    ? [{ id: "runs", label: "Runs" }, { id: "deliveries", label: "Webhook deliveries" }]
    : [{ id: "runs", label: "Runs" }];
  const activeTab: Tab = hook ? tab : "runs";
  const [runsVersion, setRunsVersion] = useState(0);
  useLayoutEffect(() => usePendingRuns.subscribe((now, before) => {
    if (before.has(task.id) && !now.has(task.id)) setRunsVersion((version) => version + 1);
  }), [task.id]);
  const run = async () => {
    if (offline || usePendingRuns.getState().has(task.id)) return;
    usePendingRuns.setState((ids) => new Set(ids).add(task.id), true);
    try {
      await api.runTask(task.id);
    } catch (failure) {
      pushToast(`Couldn't confirm the run for ${task.name}. ${toFailure(failure).message} Check Runs before trying again.`);
    } finally {
      usePendingRuns.setState((ids) => {
        const next = new Set(ids);
        next.delete(task.id);
        return next;
      }, true);
    }
  };
  const project = projects?.find((entry) => entry.id === task.project_id)?.name;
  return (
    <>
      <div className="set-back">
        <NativeButton size="sm" variant="ghost" icon={<ChevronLeft size={13} strokeWidth={1.5} aria-hidden />} onClick={onBack}>Scheduled tasks</NativeButton>
        <h2 className="set-back-title">{task.name}</h2>
        <span className="set-back-end set-task-actions">
          <NativeButton size="sm" onClick={onEdit}>Edit</NativeButton>
          <NativeButton size="sm" variant="primary" busy={running} disabled={offline} icon={<Play size={13} strokeWidth={1.5} aria-hidden />} onClick={run}>Run now</NativeButton>
        </span>
      </div>
      {offline ? <p className="banner" role="status"><CloudOff size={14} aria-hidden />You're offline. Run now is unavailable.</p> : null}
      <div className="set-facts">
        <div><span>When</span><b>{cadence(task.schedule)}</b></div>
        <div><span>Next run</span><b>{nextFiring(task)}</b></div>
        <div><span>Project</span><b>{project || task.project_id}</b></div>
        <div><span>Engine</span><b>{engineDisplayName(task.engine, engines)}</b></div>
        {task.model ? <div><span>Model</span><b>{task.model}</b></div> : null}
        {task.permission_mode ? <div><span>Permission mode</span><b>{permissionLabel(task.permission_mode)}</b></div> : null}
        <ScheduleScope threadId={task.thread_id} projectId={task.project_id} />
        <div><span>Prompt</span><b className="set-task-prompt">{task.prompt}</b></div>
      </div>
      {hook ? <WebhookAddressRow task={task} offline={offline} /> : null}
      <div role="tablist" aria-label="History" className="set-tabs" onKeyDown={(event) => tabKeys(event, (at) => setTab(tabs[at]?.id ?? "runs"))}>
        {tabs.map((entry) => (
          <button key={entry.id} type="button" role="tab" id={`task-tab-${entry.id}`} aria-selected={activeTab === entry.id} aria-controls={`task-panel-${entry.id}`}
            tabIndex={activeTab === entry.id ? 0 : -1} onClick={() => setTab(entry.id)}>{entry.label}</button>
        ))}
      </div>
      <div role="tabpanel" id={`task-panel-${activeTab}`} aria-labelledby={`task-tab-${activeTab}`}>
        {activeTab === "runs" ? <Runs key={runsVersion} task={task} /> : <Deliveries task={task} />}
      </div>
    </>
  );
}
