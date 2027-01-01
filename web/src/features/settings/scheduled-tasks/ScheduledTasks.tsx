import { ScheduledTaskDefaults } from "./ScheduledTaskDefaults"; export { ScheduledTaskDefaults };
import "../rows/advancedGroup.css";
import { chooseDraftEngine } from "../../../product/engines/draftEngine";
import { AlertTriangle, Check, ChevronRight, Clock, CloudOff, Plus, RefreshCw, X } from "lucide-react";
import "../ScheduledTasks.css";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { NETWORK_ERROR, deleteScheduledTask, saveScheduledTask, setScheduledTaskEnabled } from "../api";
import type { ScheduledTask, WebhookFilter } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { relativeTime } from "../../../lib/format";
import { cadence, offsetLabel } from "./scheduleTime";
import { taskStatus, WEEKDAYS } from "../../../product/tasks/taskSchedule";
import { submitTaskAction, useTaskActions } from "../../../product/tasks/taskActions";
import { useTaskList } from "./manualRuns";
import { ScheduleList, ScheduleScope, TaskRowScope } from "./ScheduleScope";
import { useConnectionKind } from "../../../product/state/connection";
import { navigate, redirect, useRoute } from "../../../product/state/route";
import { TaskSelectField, TaskTargetFields, TaskView } from "./TaskView";
import { TaskCheckoutField } from "./TaskCheckoutField";
import { useDeferredPointerBlur } from "./useDeferredPointerBlur";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Field, IconButton } from "../../../ui/controls";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../../ui/native";
import { PageBar } from "../../../product/ui/PageBar";
import { Empty, Loading } from "../../../product/ui/states";
const MAX_INTERVAL = 2 ** 32 - 1;
function intervalMinutes(value: string, fallback: number) {
  if (value === "") return fallback;
  const number = Number(value);
  if (!Number.isFinite(number)) return fallback;
  if (number < 1) return 1;
  if (number > MAX_INTERVAL) return fallback;
  return Number.isInteger(number) ? number : fallback;
}

type TaskKind = "interval" | "fixed_time" | "webhook" | "after_thread";

const MAX_FILTERS = 16;
const FILTER_OPS = [
  { value: "equals", label: "equals" },
  { value: "not_equals", label: "does not equal" },
  { value: "starts_with", label: "starts with" },
  { value: "in", label: "is one of" },
  { value: "exists", label: "exists" },
];

/** What a filter holds in the form: one text box, split for `in` when it is saved. */
interface FilterRow {
  path: string;
  op: string;
  value: string;
}

const toRow = (filter: WebhookFilter): FilterRow => ({
  path: filter.path,
  op: filter.op,
  value: Array.isArray(filter.value) ? filter.value.join(", ") : typeof filter.value === "string" ? filter.value : "",
});
const toFilter = ({ path, op, value }: FilterRow): WebhookFilter => ({
  path,
  op,
  value: op === "exists" ? null : op === "in" ? value.split(",").map((entry) => entry.trim()) : value,
});

/** "a", "a and b", "a, b and c": what the save reason names. */
const spokenList = (items: string[]) =>
  items.length <= 1 ? (items[0] ?? "") : `${items.slice(0, -1).join(", ")} and ${items.at(-1)}`;
function WebhookFields({
  header,
  encoding,
  prefix,
  secret,
  hasSecret,
  filters,
  dedupe,
  window: windowSeconds,
  maxAge,
  timestamp,
  change,
}: {
  header: string;
  encoding: string;
  prefix: string;
  secret: string;
  hasSecret: boolean;
  filters: FilterRow[];
  dedupe: string;
  window: string;
  maxAge: string;
  timestamp: string;
  change(patch: Record<string, string | FilterRow[]>): void;
}) {
  const setRow = (at: number, patch: Partial<FilterRow>) =>
    change({ filters: filters.map((row, index) => (index === at ? { ...row, ...patch } : row)) });
  return (
    <>
      <fieldset className="task-group">
        <legend>Signature</legend>
        <Field label="Header">
          {(props) => <input {...props} placeholder="X-Hub-Signature-256" value={header} onChange={(event) => change({ header: event.target.value })} />}
        </Field>
        <TaskSelectField
          label="Encoding"
          value={encoding}
          options={[{ value: "hex", label: "Hex" }, { value: "base64", label: "Base64" }]}
          onChange={(next) => change({ encoding: next })}
        />
        <Field label="Prefix">
          {(props) => <input {...props} placeholder="sha256=" value={prefix} onChange={(event) => change({ prefix: event.target.value })} />}
        </Field>
        <Field label="Secret" hint={hasSecret ? "Saved. Leave empty to keep it." : undefined}>
          {(props) => <input {...props} type="password" autoComplete="off" value={secret} onChange={(event) => change({ secret: event.target.value })} />}
        </Field>
      </fieldset>
      <fieldset className="task-group">
        <legend>Filters</legend>
        {filters.map((row, at) => (
          <div className="task-filter" key={at}>
            <input aria-label={`Filter ${at + 1} path`} placeholder="action" value={row.path} onChange={(event) => setRow(at, { path: event.target.value })} />
            <NativeSelect
              ariaLabel={`Filter ${at + 1} test`}
              value={row.op}
              options={FILTER_OPS}
              onChange={(next) => setRow(at, { op: next })}
            />
            {row.op === "exists" ? null : (
              <input aria-label={`Filter ${at + 1} value`} placeholder="Value" value={row.value} onChange={(event) => setRow(at, { value: event.target.value })} />
            )}
            <IconButton label={`Remove filter ${at + 1}`} onClick={() => change({ filters: filters.filter((_, index) => index !== at) })}>
              <X size={14} aria-hidden />
            </IconButton>
          </div>
        ))}
        <NativeButton
          size="sm"
          icon={<Plus size={14} strokeWidth={1.5} aria-hidden />}
          disabled={filters.length >= MAX_FILTERS}
          onClick={() => change({ filters: [...filters, { path: "", op: "equals", value: "" }] })}
        >
          Add filter
        </NativeButton>
      </fieldset>
      <fieldset className="task-group">
        <legend>Repeats and old deliveries</legend>
        <Field label="Skip repeats of this field">
          {(props) => <input {...props} placeholder="delivery.id" value={dedupe} onChange={(event) => change({ dedupe: event.target.value })} />}
        </Field>
        <Field label="Within (seconds)">
          {(props) => <input {...props} type="number" min="1" value={windowSeconds} onChange={(event) => change({ window: event.target.value })} />}
        </Field>
        <Field label="Timestamp field">
          {(props) => <input {...props} placeholder="sent_at" value={timestamp} onChange={(event) => change({ timestamp: event.target.value })} />}
        </Field>
        <Field label="Skip after (seconds)">
          {(props) => <input {...props} type="number" min="1" value={maxAge} onChange={(event) => change({ maxAge: event.target.value })} />}
        </Field>
      </fieldset>
    </>
  );
}
/** Adds a task, or edits one. What this form doesn't show goes back as it came. */
function TaskDialog({ task, onClose, onSaved }: { task: ScheduledTask | null; onClose(deleted?: boolean): void; onSaved(): void }) {
  const offline = useConnectionKind() !== null;
  const [saving, setSaving] = useState(false);
  const [deleting, setDeleting] = useState(false);
  /** Null while the workspace read is still out, so the form can say so instead of showing nothing. */
  const projectList = useVisibleProjects();
  const projects = useMemo(() => projectList ?? [], [projectList]);
  const engineList = useWorkspace((state) => state.engines.data);
  const installedEngines = useMemo(() => (engineList ?? []).filter((entry) => entry.installed), [engineList]);
  const [name, setName] = useState(task?.name ?? "");
  const [touched, setTouched] = useState(false);
  const nameBlur = useDeferredPointerBlur(() => setTouched(true));
  const [prompt, setPrompt] = useState(task?.prompt ?? "");
  const [minutes, setMinutes] = useState(String(task?.schedule.every_minutes ?? 60));
  const lastValidMinutes = useRef(intervalMinutes(String(task?.schedule.every_minutes ?? 60), 60));
  const [kind, setKind] = useState<TaskKind>((task?.schedule.kind as TaskKind | undefined) ?? "interval");
  const [fixedOffset, setFixedOffset] = useState(task?.schedule.kind === "fixed_time" ? task.schedule.utc_offset_minutes : null);
  const offset = fixedOffset ?? -new Date().getTimezoneOffset();
  const [time, setTime] = useState(task?.schedule.time ?? "09:00");
  const [weekdays, setWeekdays] = useState<number[]>(task?.schedule.weekdays ?? []);
  const [project, setProject] = useState(task?.project_id ?? "");
  const [threadId, setThreadId] = useState(task?.thread_id ?? "");
  const [hook, setHook] = useState({
    header: task?.signature?.header ?? "",
    encoding: task?.signature?.encoding ?? "hex",
    prefix: task?.signature?.prefix ?? "",
    secret: "",
    filters: (task?.filters ?? []).map(toRow),
    dedupe: task?.dedupe?.path ?? "",
    window: String(task?.dedupe?.window_seconds ?? 3600),
    maxAge: task?.max_age_seconds ? String(task.max_age_seconds) : "",
    timestamp: task?.timestamp_path ?? "",
  });
  const threads = useWorkspace(
    useShallow((state) =>
      project ? Object.values(state.threads).filter((thread) => thread.project_id === project) : [],
    ),
  );
  const [after, setAfter] = useState(task?.schedule.after_thread ?? "");
  const [onlySuccess, setOnlySuccess] = useState(task?.schedule.only_on_success ?? false);
  const [error, setError] = useState<string | null>(null);
  const [engine, setEngine] = useState(() => task?.engine ?? chooseDraftEngine(installedEngines, null, false)?.id ?? "");
  const [model, setModel] = useState(task?.model ?? "");
  const [permissionMode, setPermissionMode] = useState(task?.permission_mode ?? "");
  // The dialog can open before the workspace read answers, so the list arrives after it: adopt its first project.
  useEffect(() => {
    if (project || projects.length === 0) return;
    setProject(projects[0]?.id ?? "");
  }, [project, projects]);
  useEffect(() => {
    if (engine || installedEngines.length === 0) return;
    setEngine(chooseDraftEngine(installedEngines, null, false)?.id ?? "");
  }, [engine, installedEngines]);
  const readingProjects = projectList === null;
  const noProjects = projectList !== null && projectList.length === 0;
  /** The chosen project has to be one this form offers, or Save would post a project the person cannot see. A task being edited keeps its own project even when it is not in the list. */
  const ownProject = task?.project_id && project === task.project_id && !projects.some((entry) => entry.id === project);
  const projectChosen = project !== "" && (ownProject || projects.some((entry) => entry.id === project));
  const projectPlaceholder = readingProjects ? "Loading projects…" : noProjects ? "No projects yet" : "Choose a project";
  const readingEngines = engineList === null;
  const noEngines = engineList !== null && installedEngines.length === 0;
  const ownEngine = task?.engine && engine === task.engine && !installedEngines.some((entry) => entry.id === engine) ? engine : null;
  const engineChosen = engine !== "" && (ownEngine !== null || installedEngines.some((entry) => entry.id === engine));
  const enginePlaceholder = readingEngines ? "Loading providers…" : noEngines ? "No providers yet" : "Choose an engine";
  /** Why Save is off, in words, so the disabled state is never silent. */
  const saveReasonId = useId();
  /**
   * A whole number these fields draw with `min="1"`, below it or not a number at all. The interval is not
   * listed: it clamps to one minute on blur and on save.
   * Left out of the request instead of being sent, because the service refuses it.
   */
  const belowOne = (text: string) => text.trim() !== "" && !(Number(text) >= 1);
  const missing = [
    !name.trim() ? "a name" : "",
    !prompt.trim() ? "what the agent should do" : "",
    !projectChosen ? "a project" : "",
    !engineChosen ? "a provider" : "",
    kind === "after_thread" && !after ? "a thread to follow" : "",
    kind === "webhook" && hook.dedupe.trim() && (hook.window.trim() === "" || belowOne(hook.window)) ? "a window of at least 1 second" : "",
    kind === "webhook" && belowOne(hook.maxAge) ? "a skip time of at least 1 second" : "",
  ].filter(Boolean);
  const saveReason = missing.length > 0 ? `${task ? "Save changes" : "Save task"} needs ${spokenList(missing)}.` : null;
  const save = async () => {
    if (offline || saving || missing.length || !engineChosen) return;
    setSaving(true);
    setError(null);
    try {
      const boundThread = threadId ? { thread_id: threadId } : {};
      const webhook =
        kind === "webhook"
          ? {
              signature: hook.header.trim()
                ? { header: hook.header.trim(), encoding: hook.encoding, prefix: hook.prefix }
                : undefined,
              secret: hook.secret || undefined,
              filters: hook.filters.filter((row) => row.path.trim()).map(toFilter),
              dedupe: hook.dedupe.trim() ? { path: hook.dedupe.trim(), window_seconds: Number(hook.window) } : undefined,
              max_age_seconds: hook.maxAge ? Number(hook.maxAge) : undefined,
              timestamp_path: hook.timestamp.trim() || undefined,
            }
          : {};
      await saveScheduledTask(task ? task.id : null, {
        ...boundThread,
        ...webhook,
        project_id: project,
        name,
        prompt, engine,
        model: model || undefined,
        permission_mode: permissionMode || undefined,
        prerequisite: task?.prerequisite,
        schedule: {
          ...task?.schedule,
          kind,
          every_minutes: kind === "interval" ? intervalMinutes(minutes, lastValidMinutes.current) : null,
          time: kind === "fixed_time" ? time : null,
          weekdays: kind === "fixed_time" ? weekdays : [],
          utc_offset_minutes: offset,
          after_thread: kind === "after_thread" ? after : undefined,
          only_on_success: kind === "after_thread" && onlySuccess,
        },
      });
      onSaved();
      onClose();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setSaving(false);
    }
  };
  return (
    <Dialog
      title={task ? "Edit scheduled task" : "New scheduled task"}
      className="task-dialog"
      {...nameBlur.dialogProps}
      onClose={() => onClose()}
      footer={
        <>
          {error ? <p className="field-error task-dialog-error" role="alert">{error}</p> : null}
          {task ? <NativeButton variant="ghost" className="task-delete" disabled={offline || saving} onClick={() => setDeleting(true)}>Delete task…</NativeButton> : null}
          <NativeButton variant="ghost" onClick={() => onClose()}>
            Cancel
          </NativeButton>
          <NativeButton variant="primary" busy={saving} focusableWhenBusy disabled={offline || missing.length > 0} aria-describedby={saveReason ? saveReasonId : undefined} onClick={() => void save()}>
            {task ? "Save changes" : "Save task"}
          </NativeButton>
        </>
      }
    >
      <Field label="Name" reserveError error={touched && !name.trim() ? "Give the task a name." : undefined}>
        {(props) => <input {...props} required placeholder="Name this task" value={name}
          onChange={(event) => { setTouched(true); setName(event.target.value); }} onBlur={nameBlur.onBlur} />}
      </Field>
      <Field label="What should the agent do?">
        {(props) => <textarea {...props} rows={3} value={prompt} onChange={(event) => setPrompt(event.target.value)} />}
      </Field>
      <TaskSelectField
        label="Project"
        hint={noProjects ? "No projects yet. Add one in Settings › Projects, then come back." : undefined}
        value={projectChosen ? project : ""}
        options={[
          ...(projectChosen ? [] : [{ value: "", label: projectPlaceholder, disabled: true }]),
          ...(ownProject ? [{ value: project, label: "This task's project" }] : []),
          ...projects.map((entry) => ({ value: entry.id, label: entry.name })),
        ]}
        onChange={(next) => {
          setProject(next);
          if (next !== project) setThreadId("");
        }}
      />
      {projectChosen ? (
        <TaskCheckoutField
          project={projects.find((entry) => entry.id === project)}
          threads={threads}
          value={threadId}
          savedThreadId={task?.project_id === project ? task.thread_id : null}
          onChange={setThreadId}
        />
      ) : null}
      <TaskTargetFields engine={engine} model={model} permissionMode={permissionMode}
        engineValue={engineChosen ? engine : ""}
        engineHint={noEngines ? "No providers yet. Add one in Settings › Providers, then come back." : undefined}
        engineOptions={[
          ...(engineChosen ? [] : [{ value: "", label: enginePlaceholder, disabled: true }]),
          ...(ownEngine ? [{ value: ownEngine, label: "This task's engine" }] : []),
          ...installedEngines.map((entry) => ({ value: entry.id, label: entry.name })),
        ]} onEngine={setEngine} onModel={setModel} onPermission={setPermissionMode} />
      <TaskSelectField
        label="Schedule" value={kind}
        options={[
          { value: "interval", label: "Every few minutes" }, { value: "fixed_time", label: "At a time" },
          { value: "webhook", label: "From a webhook" }, { value: "after_thread", label: "After another thread" },
        ]}
        onChange={(next) => {
          if (next === "fixed_time" && fixedOffset === null) setFixedOffset(-new Date().getTimezoneOffset());
          setKind(next as typeof kind);
        }}
      />
      {kind === "interval" ? (
        <Field label="Every (minutes)">
          {(props) => (
            <input {...props} type="number" min="1" value={minutes} onChange={(event) => {
              const value = event.target.value;
              const number = Number(value);
              if (value !== "" && Number.isInteger(number) && number >= 1 && number <= MAX_INTERVAL) lastValidMinutes.current = number;
              setMinutes(value);
            }} onBlur={() => {
              const value = intervalMinutes(minutes, lastValidMinutes.current);
              lastValidMinutes.current = value;
              setMinutes(String(value));
            }} />
          )}
        </Field>
      ) : null}
      {kind === "fixed_time" ? (
        <>
          <Field label="Time">{(props) => <input {...props} type="time" value={time} onChange={(event) => setTime(event.target.value)} />}</Field>
          <p className="field-hint">Fixed at {offsetLabel(offset)}. This schedule does not adjust for daylight saving.</p>
          <fieldset className="task-days">
            <legend>Days, none for every day</legend>
            {WEEKDAYS.map((day, at) => {
              const checked = weekdays.includes(at);
              return (
                <label key={day}>
                  <button
                    type="button"
                    role="checkbox"
                    aria-checked={checked}
                    aria-label={day}
                    className="task-day-check"
                    onClick={() =>
                      setWeekdays(checked ? weekdays.filter((entry) => entry !== at) : [...weekdays, at])
                    }
                  >
                    {checked ? <Check size={11} strokeWidth={2} aria-hidden /> : null}
                  </button>
                  {day}
                </label>
              );
            })}
          </fieldset>
        </>
      ) : null}
      {kind === "webhook" ? (
        <WebhookFields {...hook} hasSecret={task?.has_secret ?? false} change={(patch) => setHook({ ...hook, ...patch })} />
      ) : null}
      {kind === "after_thread" ? (
        <>
          <TaskSelectField
            label="Thread"
            value={after}
            options={[
              { value: "", label: "Choose a thread" },
              ...threads.map((thread) => ({ value: thread.id, label: thread.title })),
            ]}
            onChange={setAfter}
          />
          <ToggleSwitch
            checked={onlySuccess}
            onChange={setOnlySuccess}
            label="Only when it succeeds"
          />
        </>
      ) : null}
      {projectChosen && <ScheduleScope threadId={threadId || null} projectId={project} />}
      {offline && <p role="status">Reconnect to save changes. Your edits are still here.</p>}
      {saveReason ? <p id={saveReasonId} className="field-hint">{saveReason}</p> : null}
      {deleting && !offline && task ? (
        <ConfirmDialog title={`Delete ${task.name}?`} confirmLabel="Delete task" tone="danger" onClose={() => setDeleting(false)}
          onConfirm={async () => { await deleteScheduledTask(task.id); onSaved(); onClose(true); }}>
          <p>The task stops running. Threads it already started stay.</p>
        </ConfirmDialog>
      ) : null}
    </Dialog>
  );
}
/** Where the last firing ended: nothing yet, running or started, or the reason it failed. */
function LastRun({ task }: { task: ScheduledTask }) {
  const { tone, text } = taskStatus(task);
  if (tone === "idle") return <span className="task-last">—</span>;
  const when = task.last_run_at ? relativeTime(task.last_run_at) : "";
  if (tone === "neutral") return <span className="task-last">{text}</span>;
  if (tone === "fail") {
    return (
      <span className="task-last" data-tone="fail">
        <X size={12} aria-hidden />
        {text}
      </span>
    );
  }
  return (
    <span className="task-last">
      <Clock size={12} aria-hidden />
      {when ? `Started ${when.toLowerCase()}` : "Started"}
    </span>
  );
}
/** Scheduled tasks as a page of their own, reached from the sidebar. */
export function ScheduledTasksPage() {
  const [creating, setCreating] = useState(false);
  const [defaultsOpen, setDefaultsOpen] = useState(false);
  const offline = useConnectionKind() !== null;
  const pushToast = useUi((state) => state.pushToast);
  const projects = useVisibleProjects();
  const route = useRoute();
  const selection = route.name === "tasks" ? route : undefined;
  const linkedId = selection?.task;
  const tasks = useTaskList();
  const current = linkedId === undefined ? undefined : tasks.data?.find((task) => task.id === linkedId);
  // Keep the draft mounted if a delayed recovery read omits the task during editing.
  const [snapshot, setSnapshot] = useState<ScheduledTask>();
  const editingId = selection?.edit ? linkedId : undefined;
  const draftTask = editingId === undefined ? undefined : snapshot?.id === editingId ? snapshot : current;
  if (snapshot !== draftTask) setSnapshot(draftTask);
  const openTask = current ?? draftTask;
  const select = (task?: string, edit?: boolean) => {
    if (linkedId !== undefined) redirect({ name: "tasks", task, edit });
    else navigate({ name: "tasks", task, edit });
  };
  const closeEditor = (deleted = false) => {
    setCreating(false);
    if (linkedId !== undefined) select(deleted ? undefined : linkedId);
  };

  const pending = useTaskActions();
  const newTask = (
    <NativeButton size="sm" variant="primary" disabled={offline} icon={<Plus size={14} strokeWidth={1.5} aria-hidden />} onClick={() => setCreating(true)}>
      New task
    </NativeButton>
  );
  const empty = tasks.status === "ready" && tasks.data.length === 0;
  const content = linkedId !== undefined && tasks.status === "ready" && !openTask ? (
    <div className="tasks-body tasks-missing">
      <Empty title="Task unavailable">
        <p role="status">This task was removed or is no longer available.</p>
        <NativeButton onClick={() => select()}>Back to scheduled tasks</NativeButton>
      </Empty>
    </div>
  ) : openTask ? (
    <TaskView refreshing={tasks.refreshing || tasks.status !== "ready"} key={openTask.id} task={openTask} onBack={() => select()} onEdit={() => select(openTask.id, true)} />
  ) : (
    <>
      <PageBar actions={empty ? undefined : newTask}>
        <h1 tabIndex={-1} data-page-title>
          Scheduled tasks
        </h1>
      </PageBar>
      <div className="tasks-body">
        {offline ? <p className="banner" role="status"><CloudOff size={14} aria-hidden />You're offline. New task is unavailable.</p> : null}
        {tasks.status === "loading" ? (
          <Loading label="Loading tasks" rows={3} />
        ) : tasks.status === "error" ? (
          <p className="banner banner-err" role="alert"><AlertTriangle size={14} aria-hidden />
            {tasks.error.code === NETWORK_ERROR ? "Couldn't load your tasks. The Orbyn service stopped answering. Your tasks are saved." : `Couldn't load your tasks. ${tasks.error.message}`}
            <NativeButton size="sm" className="set-back-end" icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} onClick={tasks.reload}>Retry</NativeButton></p>
        ) : tasks.data.length === 0 ? (
          <Empty title="No scheduled tasks">
            <p>Run a prompt on a schedule: dependency updates, issue triage, a weekly audit.</p>
            <NativeButton variant="primary" size="sm" disabled={offline} icon={<Plus size={14} strokeWidth={1.5} aria-hidden />} onClick={() => setCreating(true)}>New task</NativeButton>
          </Empty>
        ) : (
          <div className="task-table" role="table" aria-label="Tasks">
            <div className="task-row task-head" role="row">
              <span role="columnheader">Task</span>
              <span role="columnheader">When</span>
              <span role="columnheader">Last run</span>
              <span role="columnheader">On</span>
              <span role="columnheader" className="sr-only">Actions</span>
            </div>
            {tasks.data.map((task) => {
              const project = projects?.find((entry) => entry.id === task.project_id);
              return (
                <div className="task-row" role="row" key={task.id} data-paused={task.enabled ? undefined : true}
                  onClick={(event) => { if (!(event.target as HTMLElement).closest("button, input, a")) select(task.id); }}>
                  <span role="cell" className="task-name">
                    <button type="button" className="set-link" aria-label={`Open ${task.name}`} onClick={() => select(task.id)}><b>{task.name}</b></button>
                    <TaskRowScope task={task} project={project} />
                  </span>
                  <span role="cell" className="task-when" data-label="When">
                    {cadence(task.schedule)}
                  </span>
                  <span role="cell" data-label="Last run">
                    <LastRun task={task} />
                  </span>
                  <span role="cell">
                    <ToggleSwitch
                      disabled={offline || tasks.refreshing || pending.has(task.id)}
                      checked={task.enabled}
                      onChange={(checked) => void submitTaskAction(task.id, "toggle", async () => {
                        await setScheduledTaskEnabled(task.id, checked);
                      }).catch((failure: unknown) => pushToast(`Couldn't do that. ${toFailure(failure).message}`))}
                      label={`Enable ${task.name}`}
                      hideLabel
                    />
                  </span>
                  <span role="cell" className="task-actions">
                    <NativeButton size="sm" aria-label={`Edit ${task.name}`} onClick={() => select(task.id, true)}>Edit</NativeButton>
                  </span>
                </div>
              );
            })}
          </div>
        )}
        <section className="set-adv" aria-label="Defaults">
          <button
            type="button"
            className="set-adv-toggle"
            aria-expanded={defaultsOpen}
            aria-controls="tasks-defaults-body"
            onClick={() => setDefaultsOpen((open) => !open)}
          >
            <ChevronRight size={14} strokeWidth={1.75} className="set-adv-chevron" data-open={defaultsOpen ? "true" : undefined} aria-hidden />
            <span className="set-adv-label">Defaults</span>
            {!defaultsOpen ? <span className="set-adv-summary">Usage limit guard and run notifications</span> : null}
          </button>
          <div id="tasks-defaults-body" className="set-adv-body" hidden={!defaultsOpen}>
            {defaultsOpen ? <ScheduledTaskDefaults /> : null}
          </div>
        </section>
      </div>
    </>
  );
  const editing = selection?.edit && openTask ? openTask : null;
  const dialog = editing || (creating && linkedId === undefined)
    ? <TaskDialog key={editing ? `edit:${editing.id}` : "new"} task={editing} onClose={closeEditor} onSaved={tasks.reload} /> : null;
  const body = <div className="tasks-page">{content}{dialog}</div>;
  return openTask && tasks.data ? (
    <div className="schedule-detail">
      <ScheduleList tasks={tasks.data} selected={openTask.id} onPick={(id) => select(id)} />
      {body}
    </div>
  ) : body;
}
