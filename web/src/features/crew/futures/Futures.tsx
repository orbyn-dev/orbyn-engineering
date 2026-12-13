import { ArrowLeft, ArrowRight, GitFork, History, Trash2 } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type Ref } from "react";
import { createPortal } from "react-dom";
import type { FuturesBehavior } from "../../../generated/FuturesBehavior";
import type { FuturesChoice } from "../../../generated/FuturesChoice";
import type { FuturesDecision } from "../../../generated/FuturesDecision";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import type { FuturesFixture } from "../../../generated/FuturesFixture";
import type { FuturesModel } from "../../../generated/FuturesModel";
import type { FuturesOperation } from "../../../generated/FuturesOperation";
import type { FuturesProject } from "../../../generated/FuturesProject";
import { useConnection } from "../../../product/state/connection";
import { Button, Field, IconButton, Pill } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { futuresApi } from "./api";
import { behaviors, choices, events, explanations, fixtures, modes, statuses } from "./labels";
import { CopyBrief } from "./CopyBrief";
import { blankModel, ModelFields, ModelSummary } from "./Model";
import { Guidance, Report } from "./Report";
import "./futures.css";

type Scope = { projectId: string; threadId: string };
type Pending = "load" | "configure" | "preview" | "inspect" | "start" | "cancel" | "decide" | "delete";
type Kind = FuturesOperation["kind"];

export function FuturesAction({ projectId, threadId }: Scope) {
  const [open, setOpen] = useState(false);
  const remote = useConnection((state) => state.remote);
  if (remote) return null;
  return <>
    <IconButton label="Explore consequences" aria-haspopup="dialog" onClick={() => setOpen(true)}>
      <GitFork size={16} aria-hidden />
    </IconButton>
    {open && createPortal(<FuturesDialog projectId={projectId} threadId={threadId} onClose={() => setOpen(false)} />, document.body)}
  </>;
}

function Setup({ busy, initial, initialModel, firstRequirement, onPreview }: {
  busy: boolean; initial?: FuturesOperation; initialModel?: FuturesModel;
  firstRequirement: Ref<HTMLInputElement>;
  onPreview(operation: FuturesOperation, model?: FuturesModel): void;
}) {
  const [fixture, setFixture] = useState<FuturesFixture>(initial?.fixture ?? "theme");
  const [kind, setKind] = useState<Kind>(initial?.kind ?? "paradox");
  const [customize, setCustomize] = useState(!!initialModel);
  const [model, setModel] = useState<FuturesModel>(initialModel ?? blankModel);
  const useModel = kind === "paradox" && customize;
  const [picks, setPicks] = useState<FuturesBehavior[]>(
    initial?.kind === "combine" ? initial.behaviors : ["explicitOverride", "offlineAccess"],
  );
  return <>
    <div className="futures-fields">
      <Field label="Example">{(props) =>
        <select {...props} value={fixture} disabled={busy} onChange={(event) => setFixture(event.target.value as FuturesFixture)}>
          {Object.entries(fixtures).map(([id, title]) => <option key={id} value={id}>{title}</option>)}
        </select>}
      </Field>
      <Field label="Experiment">{(props) =>
        <select {...props} value={kind} disabled={busy} onChange={(event) => setKind(event.target.value as Kind)}>
          {Object.entries(modes).map(([id, title]) => <option key={id} value={id}>{title}</option>)}
        </select>}
      </Field>
    </div>
    <section className="futures-note">
      <strong>{events[fixture]}</strong>
      <p>{explanations[kind]}</p>
      {kind === "combine" && <fieldset disabled={busy}>
        <legend>Requirements</legend>
        {(Object.keys(behaviors) as FuturesBehavior[]).map((id, index) => (
          <label key={id}><input ref={index === 0 ? firstRequirement : undefined} type="checkbox" checked={picks.includes(id)}
            onChange={(event) => setPicks(event.target.checked ? [...picks, id] : picks.filter((pick) => pick !== id))} />
            {behaviors[id]}</label>
        ))}
      </fieldset>}
    </section>
    {kind === "paradox" && <details open={customize} onToggle={(event) => setCustomize(event.currentTarget.open)}>
      <summary>Model a project setting</summary>
      <p>Use the example’s values with your own storage and restart rules. Closing this section restores the built-in example.</p>
      {customize && <ModelFields busy={busy} model={model} onChange={setModel} />}
    </details>}
    <div className="futures-actions">
      <Button tone="primary" disabled={busy || (kind === "combine" && picks.length < 2) || (useModel && !model.label.trim())}
        onClick={() => onPreview(kind === "combine" ? { kind, fixture, behaviors: picks } : { kind, fixture },
          useModel ? {...model, label: model.label.trim()} : undefined)}>
        Preview experiment <ArrowRight size={14} aria-hidden />
      </Button>
    </div>
  </>;
}

function Decision({ record, busy, decide }: {
  record: FuturesExperiment; busy: boolean; decide(input: FuturesDecision): void;
}) {
  const [selected, setSelected] = useState<FuturesChoice | "">("");
  const [rule, setRule] = useState("");
  const options: FuturesChoice[] = record.operation.kind === "paradox"
    ? ["preserve", "policy", "custom", "defer", "dismiss"] : ["custom", "defer", "dismiss"];
  const save = () => {
    if (!selected) return;
    decide({ digest: record.digest, choice: selected, ...(selected === "custom" ? {rule: rule.trim()} : {}) });
  };
  return (
    <section className="futures-decision">
      <Field label="Your decision">{(props) =>
        <select {...props} disabled={busy} value={selected} onChange={(event) => setSelected(event.target.value as FuturesChoice)}>
          <option value="">Choose a rule or defer</option>
          {options.map((option) => <option key={option} value={option}>{choices[option]}</option>)}
        </select>}
      </Field>
      {selected === "custom" && <Field label="Your rule" hint="Use one line without secrets. Custom rules are recorded without replay.">
        {(props) => <input {...props} value={rule} maxLength={300} disabled={busy} onChange={(event) => setRule(event.target.value)} />}
      </Field>}
      <div className="futures-line">
        <span>Records intent on this device. No code changes.</span>
        <Button tone="primary" disabled={busy || !selected || (selected === "custom" && !rule.trim())} onClick={save}>
          {selected === "preserve" || selected === "policy" ? "Save and replay" : "Save decision"}
        </Button>
      </div>
    </section>
  );
}

function errorText(reason: unknown) {
  return reason instanceof Error ? reason.message : "Couldn’t load this experiment. Refresh to check its status.";
}

function FuturesDialog({ projectId, threadId, onClose }: Scope & {onClose(): void}) {
  const api = useMemo(() => futuresApi(projectId), [projectId]);
  const [project, setProject] = useState<FuturesProject>();
  const [selected, setSelected] = useState<string>();
  const [initial, setInitial] = useState<FuturesOperation>();
  const [initialModel, setInitialModel] = useState<FuturesModel>();
  const [confirm, setConfirm] = useState<"disable" | "delete">();
  const [error, setError] = useState("");
  const [pending, setPending] = useState<Pending | null>("load");
  const generation = useRef<symbol | null>(null);
  const active = useRef<Pending | null>(null);
  const marker = useRef<HTMLHeadingElement>(null);
  const firstRequirement = useRef<HTMLInputElement>(null);
  const revising = useRef(false);
  const record = project?.experiments.find((item) => item.id === selected);
  const busy = pending !== null;
  const running = pending === "start" || record?.status === "running";

  useEffect(() => {
    const controller = new AbortController();
    void api.list(controller.signal).then((data) => {
      if (!controller.signal.aborted) setProject(data);
    }).catch((reason: unknown) => {
      if (!controller.signal.aborted) setError(errorText(reason));
    }).finally(() => {
      if (!controller.signal.aborted) setPending(null);
    });
    return () => { controller.abort(); generation.current = null; };
  }, [api]);

  useEffect(() => {
    if (revising.current && firstRequirement.current) firstRequirement.current.focus();
    else marker.current?.focus();
    revising.current = false;
  }, [selected, record?.status]);

  // A cancel can overtake a long-running start. A late start response must never undo it.
  const perform = async <T,>(action: Pending, send: () => Promise<T>, apply: (result: T) => void) => {
    if (active.current && !(active.current === "start" && action === "cancel")) return;
    const ticket = Symbol(action);
    generation.current = ticket;
    active.current = action;
    setPending(action);
    setError("");
    setConfirm(undefined);
    try {
      const result = await send();
      if (ticket === generation.current) apply(result);
    } catch (reason) {
      if (ticket === generation.current) setError(errorText(reason));
    } finally {
      if (ticket === generation.current) {
        active.current = null;
        setPending(null);
      }
    }
  };

  const update = (value: FuturesExperiment) => {
    setProject((current) => current && ({
      ...current,
      experiments: [value, ...current.experiments.filter((old) => old.id !== value.id)],
    }));
    setSelected(value.id);
  };
  const refresh = () => void perform("load", () => api.list(), setProject);
  const configure = (enabled: boolean) => void perform("configure", () => api.configure(enabled), setProject);
  const history = project?.experiments.slice().sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)) ?? [];
  const back = () => {
    setInitial(record?.operation);
    setInitialModel(record?.model);
    setSelected(undefined);
    setConfirm(undefined);
    setError("");
  };
  const canDecide = record?.status === "awaitingDecision" || record?.status === "deferred";
  const remove = (id: string) => void perform("delete", () => api.remove(id), () => {
    setProject((current) => current && ({...current, experiments: current.experiments.filter((row) => row.id !== id)}));
    back();
  });

  return (
    <Dialog className="futures-dialog" title="Explore consequences" onClose={onClose} showClose
      busy={busy && pending !== "load" && pending !== "start"}>
      <div className="futures-scope"><Pill>Local simulation</Pill> Synthetic data only. No project code runs or changes.</div>
      {pending === "load" && <p role="status">Loading experiments…</p>}
      {error && <div role="alert" className="futures-line"><span>{error}</span>
        <Button small disabled={busy} onClick={refresh}>Refresh</Button></div>}
      {project && !record && <>
        {!project.enabled ? <section className="futures-note">
          <strong>Try a future change before you build it.</strong>
          <p>Compare how two people experience the same setting after a policy change. This project’s replays and decisions stay on this device.</p>
          <Button tone="primary" disabled={busy} onClick={() => configure(true)}>Enable for this project</Button>
        </section> : <Setup busy={busy} firstRequirement={firstRequirement} initial={initial} initialModel={initialModel} onPreview={(operation, model) =>
          void perform("preview", () => api.preview({operation, threadId, ...(model ? {model} : {})}), update)} />}
        <section className="futures-history">
          <div className="futures-line">
            <h3 tabIndex={-1} ref={marker}><History size={15} aria-hidden /> Project history</h3>
            <Button small tone="quiet" disabled={busy} onClick={refresh}>Refresh</Button>
          </div>
          {!history.length && <p>No saved experiments yet.</p>}
          {history.map((row) => <button className="futures-row" type="button" key={row.id} disabled={busy}
            onClick={() => void perform("inspect", () => api.inspect(row.id), update)}>
            <span><strong>{row.model?.label ?? fixtures[row.operation.fixture]}</strong> · {modes[row.operation.kind]}
              <small>{new Date(row.updatedAt).toLocaleString()}</small></span>
            <span>{statuses[row.status]}</span>
          </button>)}
        </section>
        {project.enabled && (confirm === "disable" ? <div className="futures-line">
          <span>Disable Futures and cancel pending previews and running experiments? Saved results stay here.</span>
          <div className="futures-actions"><Button small disabled={busy} onClick={() => setConfirm(undefined)}>Keep enabled</Button>
            <Button small tone="danger" disabled={busy} onClick={() => configure(false)}>Disable Futures</Button></div>
        </div> : <div><Button small tone="quiet" disabled={busy} onClick={() => setConfirm("disable")}>Disable for this project</Button></div>)}
      </>}
      {project && record && <>
        <div className="futures-line">
          <Button small tone="quiet" disabled={busy} onClick={back} icon={<ArrowLeft size={14} aria-hidden />}>Experiments</Button>
          <span role="status"><Pill>{pending === "start" ? "Starting replay…" : statuses[record.status]}</Pill></span>
        </div>
        <section className="futures-heading">
          <h3 tabIndex={-1} ref={marker}>{record.model?.label ?? fixtures[record.operation.fixture]} · {modes[record.operation.kind]}</h3>
          <p>{events[record.operation.fixture]}</p>
          {record.threadId && record.threadId !== threadId && <p>Saved in a different thread. A new replay will use this thread’s profile.</p>}
          <p>Revision <code title={record.revision}>{record.revision.slice(0, 12)}</code></p>
        </section>
        {record.model && <ModelSummary model={record.model} />}
        {record.status === "stale" && <p>The original inputs changed. Create a new preview to continue.</p>}
        {record.status === "proposed" && !running && <section className="futures-note">
          <p>{explanations[record.operation.kind]}</p>
          {record.operation.kind === "combine" &&
            <ul>{record.operation.behaviors.map((id) => <li key={id}>{behaviors[id]}</li>)}</ul>}
          <p>Up to 60 seconds. You can stop the replay.</p>
        </section>}
        <Report record={record} key={`report-${record.id}`} />
        {canDecide && project.enabled && record.operation.kind === "combine" &&
          <div><Button small disabled={busy} onClick={() => { revising.current = true; back(); }}>Revise requirements</Button></div>}
        {record.decision && <p><strong>Saved choice</strong> · {record.decision.rule ?? choices[record.decision.choice]}</p>}
        {canDecide && project.enabled && <Decision key={`choice-${record.id}`} record={record} busy={busy}
          decide={(input) => void perform("decide", () => api.decide(record.id, input), update)} />}
        <Guidance record={record} />
        {record.report != null && <CopyBrief key={`brief-${record.id}-${record.updatedAt}`} record={record} />}
        {record.status === "proposed" && !running && project.enabled && <div className="futures-actions">
          <Button tone="primary" disabled={busy} onClick={() => void perform("start", () => api.start(record), update)}>Run replay</Button>
        </div>}
        {running && <div className="futures-actions">
          <Button small disabled={busy} onClick={() => void perform("inspect", () => api.inspect(record.id), update)}>Check status</Button>
          <Button small disabled={busy && pending !== "start"} onClick={() => void perform("cancel", () => api.cancel(record.id), update)}>Stop replay</Button>
        </div>}
        {!running && <div className="futures-line">
          {confirm === "delete" ? <>
            <span>Delete this experiment and its saved decision?</span>
            <div className="futures-actions">
              <Button small disabled={busy} onClick={() => setConfirm(undefined)}>Keep</Button>
              <Button small tone="danger" disabled={busy} onClick={() => remove(record.id)}>Delete permanently</Button>
            </div>
          </> : <>
            <Button small tone="quiet" icon={<Trash2 size={14} aria-hidden />} disabled={busy}
              onClick={() => setConfirm("delete")}>Delete</Button>
            {(record.status === "proposed" || canDecide) &&
              <Button small tone="quiet" disabled={busy} onClick={() => void perform("cancel", () => api.cancel(record.id), update)}>Cancel experiment</Button>}
            {record.status !== "proposed" && project.enabled &&
              <Button small disabled={busy} onClick={() => void perform("preview", () => api.preview({operation: record.operation, threadId, ...(record.model ? {model: record.model} : {})}), update)}>New replay</Button>}
          </>}
        </div>}
      </>}
    </Dialog>
  );
}
