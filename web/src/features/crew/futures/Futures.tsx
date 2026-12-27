import { ArrowLeft, ArrowRight, GitFork, History, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type Ref } from "react";
import { createPortal } from "react-dom";
import { ApiFailure } from "../../../api/client";
import type { CrewDecision } from "../../../generated/CrewDecision";
import type { DecisionSaveKind } from "../../../generated/DecisionSaveKind";
import type { FuturesBehavior } from "../../../generated/FuturesBehavior";
import type { FuturesChoice } from "../../../generated/FuturesChoice";
import type { FuturesDecision } from "../../../generated/FuturesDecision";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import type { FuturesFixture } from "../../../generated/FuturesFixture";
import type { FuturesModel } from "../../../generated/FuturesModel";
import type { FuturesOperation } from "../../../generated/FuturesOperation";
import type { FuturesProject } from "../../../generated/FuturesProject";
import type { SupersedeDecisionRequest } from "../../../generated/SupersedeDecisionRequest";
import { useConnection } from "../../../product/state/connection";
import { Button, Field, IconButton, Pill } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeSelect, type NativeSelectOption } from "../../../ui/native";
import { futuresApi } from "./api";
import { behaviors, choices, events, explanations, fixtures, modes, previewExplanations, statuses } from "./labels";
import { CopyBrief } from "./CopyBrief";
import {
  ProjectDecisions,
  SaveKindSelector,
  currentDecisionVersion,
  evidenceSummary,
  findLinkedDecision,
  versionBadgeText,
} from "./Decisions";
import { blankModel, ModelFields, ModelSummary } from "./Model";
import { Guidance, Report } from "./Report";
import "./futures.css";

type Scope = { projectId: string; threadId: string };
type Pending = "load" | "preview" | "inspect" | "start" | "cancel" | "decide" | "delete" | "supersede" | "deleteDecision";
type Kind = FuturesOperation["kind"];
const fixtureOptions: readonly NativeSelectOption[] = Object.entries(fixtures).map(([value, label]) => ({ value, label }));
const modeOptions: readonly NativeSelectOption[] = Object.entries(modes).map(([value, label]) => ({ value, label }));

export function FuturesAction({ projectId, threadId, menu = false }: Scope & { menu?: boolean }) {
  const [open, setOpen] = useState(false);
  const remote = useConnection((state) => state.remote);
  if (remote) return null;
  return <>
    {menu ? (
      <button type="button" role="menuitem" className="composer-plus-item" aria-label="Explore consequences" aria-haspopup="dialog" title="Explore consequences" onClick={() => setOpen(true)}>
        <GitFork size={17} aria-hidden />
        <span className="composer-plus-label">Explore consequences</span>
      </button>
    ) : (
      <IconButton label="Explore consequences" aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <GitFork size={16} aria-hidden />
      </IconButton>
    )}
    {open && createPortal(<FuturesDialog key={JSON.stringify([projectId, threadId])} projectId={projectId} threadId={threadId} onClose={() => setOpen(false)} />, document.body)}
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
        <NativeSelect {...props} ariaLabel="Example" options={fixtureOptions} value={fixture} disabled={busy} onChange={(value) => setFixture(value as FuturesFixture)} />}
      </Field>
      <Field label="Experiment">{(props) =>
        <NativeSelect {...props} ariaLabel="Experiment" options={modeOptions} value={kind} disabled={busy} onChange={(value) => setKind(value as Kind)} />}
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
  const [saveKind, setSaveKind] = useState<DecisionSaveKind>("project_rule");
  const options: FuturesChoice[] = record.operation.kind === "paradox"
    ? ["preserve", "policy", "custom", "defer", "dismiss"] : ["custom", "defer", "dismiss"];
  const needsSaveKind = selected !== "defer" && selected !== "dismiss";
  const save = () => {
    if (!selected) return;
    decide({
      digest: record.digest,
      choice: selected,
      ...(selected === "custom" ? { rule: rule.trim() } : {}),
      ...(needsSaveKind ? { save_kind: saveKind } : {}),
    });
  };
  return (
    <section className="futures-decision">
      <Field label="Your decision">{(props) =>
        <NativeSelect
          {...props}
          ariaLabel="Your decision"
          disabled={busy}
          options={[
            { value: "", label: "Choose a rule or defer" },
            ...options.map((option) => ({ value: option, label: choices[option] })),
          ]}
          value={selected}
          onChange={(value) => setSelected(value as FuturesChoice | "")}
        />}
      </Field>
      {selected === "custom" && <Field label="Your rule" hint="Use one line without secrets. Custom rules are recorded without replay.">
        {(props) => <input {...props} value={rule} maxLength={300} disabled={busy} onChange={(event) => setRule(event.target.value)} />}
      </Field>}
      {needsSaveKind && <SaveKindSelector value={saveKind} disabled={busy} onChange={setSaveKind} />}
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

function isAuthFailure(reason: unknown): boolean {
  return reason instanceof ApiFailure && (reason.status === 401 || reason.status === 403);
}

function FuturesDialog({ projectId, threadId, onClose }: Scope & {onClose(): void}) {
  const api = useMemo(() => futuresApi(projectId), [projectId]);
  const [project, setProject] = useState<FuturesProject>();
  const [decisions, setDecisions] = useState<CrewDecision[]>([]);
  const [decisionsError, setDecisionsError] = useState("");
  const [selected, setSelected] = useState<string>();
  const [initial, setInitial] = useState<FuturesOperation>();
  const [initialModel, setInitialModel] = useState<FuturesModel>();
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [error, setError] = useState("");
  const [pending, setPending] = useState<Pending | null>("load");
  const generation = useRef<symbol | null>(null);
  const active = useRef<Pending | null>(null);
  const marker = useRef<HTMLHeadingElement>(null);
  const historyHeading = useRef<HTMLHeadingElement>(null);
  const deleteBtnRef = useRef<HTMLButtonElement>(null);
  const keepDeleteRef = useRef<HTMLButtonElement>(null);
  const deleteFocusIntent = useRef<"keep" | "delete" | null>(null);
  const offline = useConnection((state) => state.offline);
  const serviceDown = useConnection((state) => state.serviceDown);
  const disconnected = offline || serviceDown;
  const disconnectedRef = useRef(disconnected);
  const wasDisconnected = useRef(disconnected);
  const mounted = useRef(true);
  const pendingReconnect = useRef(false);
  const refreshRef = useRef<() => void>(() => {});
  const authCleared = useRef(false);
  const firstRequirement = useRef<HTMLInputElement>(null);
  const revising = useRef(false);
  const record = project?.experiments.find((item) => item.id === selected);
  const busy = pending !== null || disconnected;
  const running = pending === "start" || record?.status === "running";

  const clearAuthorizedState = useCallback(() => {
    authCleared.current = true;
    setProject(undefined);
    setDecisions([]);
    setDecisionsError("");
    setSelected(undefined);
    setConfirmDelete(false);
  }, []);

  const loadAll = useCallback(async (signal?: AbortSignal) => {
    const [futuresResult, decisionsResult] = await Promise.allSettled([
      api.list(signal),
      api.listDecisions(signal),
    ]);
    if (futuresResult.status === "rejected") throw futuresResult.reason;
    if (decisionsResult.status === "rejected" && isAuthFailure(decisionsResult.reason)) {
      throw decisionsResult.reason;
    }
    return {
      project: futuresResult.value,
      decisions: decisionsResult.status === "fulfilled" ? decisionsResult.value.decisions : null,
      decisionsError: decisionsResult.status === "rejected" ? errorText(decisionsResult.reason) : "",
    };
  }, [api]);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    const ticket = Symbol("load");
    generation.current = ticket;
    active.current = "load";
    setPending("load");
    void loadAll(controller.signal).then((data) => {
      if (!controller.signal.aborted && ticket === generation.current && !authCleared.current) {
        setProject(data.project);
        if (data.decisions) setDecisions(data.decisions);
        setDecisionsError(data.decisionsError);
      }
    }).catch((reason: unknown) => {
      if (!controller.signal.aborted && ticket === generation.current) {
        if (isAuthFailure(reason)) clearAuthorizedState();
        setError(errorText(reason));
      }
    }).finally(() => {
      if (!controller.signal.aborted && ticket === generation.current) {
        active.current = null;
        setPending(null);
        if (mounted.current && pendingReconnect.current && !disconnectedRef.current) {
          pendingReconnect.current = false;
          refreshRef.current();
        }
      }
    });
    return () => {
      controller.abort();
      if (generation.current === ticket) {
        generation.current = null;
        active.current = null;
      }
    };
  }, [clearAuthorizedState, loadAll]);

  useEffect(() => {
    if (revising.current && firstRequirement.current) firstRequirement.current.focus();
    else marker.current?.focus();
    revising.current = false;
  }, [selected, record?.status]);

  useEffect(() => {
    const intent = deleteFocusIntent.current;
    if (!intent) return;
    deleteFocusIntent.current = null;
    const activeEl = document.activeElement;
    if (activeEl && activeEl !== document.body && activeEl !== document.documentElement && activeEl.isConnected) return;
    if (intent === "keep" && confirmDelete && !running) {
      keepDeleteRef.current?.focus();
    } else if (intent === "delete" && !confirmDelete && !running) {
      deleteBtnRef.current?.focus();
    }
  }, [confirmDelete, running]);

  // A cancel can overtake a long-running start. A late start response must never undo it.
  const perform = useCallback(async <T,>(action: Pending, send: () => Promise<T>, apply: (result: T) => void): Promise<boolean> => {
    if (disconnected && action !== "cancel") return false;
    if (active.current && !(active.current === "start" && action === "cancel")) return false;
    const ticket = Symbol(action);
    generation.current = ticket;
    active.current = action;
    setPending(action);
    setError("");
    setConfirmDelete(false);
    try {
      const result = await send();
      if (ticket === generation.current) {
        apply(result);
        return true;
      }
      return false;
    } catch (reason) {
      if (ticket === generation.current) {
        if (isAuthFailure(reason)) clearAuthorizedState();
        setError(errorText(reason));
      }
      return false;
    } finally {
      if (ticket === generation.current) {
        active.current = null;
        setPending(null);
        if (mounted.current && pendingReconnect.current && !disconnectedRef.current) {
          pendingReconnect.current = false;
          refreshRef.current();
        }
      }
    }
  }, [clearAuthorizedState, disconnected]);

  const update = (value: FuturesExperiment) => {
    setProject((current) => current && ({
      ...current,
      experiments: [value, ...current.experiments.filter((old) => old.id !== value.id)],
    }));
    setSelected(value.id);
  };
  const refresh = useCallback(() => void perform("load", () => loadAll(), (data) => {
    authCleared.current = false;
    setProject(data.project);
    if (data.decisions) setDecisions(data.decisions);
    setDecisionsError(data.decisionsError);
  }), [loadAll, perform]);

  useEffect(() => {
    refreshRef.current = refresh;
  }, [refresh]);

  useEffect(() => {
    disconnectedRef.current = disconnected;
    if (disconnected) {
      setConfirmDelete(false);
      wasDisconnected.current = true;
      pendingReconnect.current = false;
      return;
    }
    if (wasDisconnected.current) {
      wasDisconnected.current = false;
      if (active.current) {
        pendingReconnect.current = true;
      } else {
        refresh();
      }
    }
  }, [disconnected, refresh]);
  const history = project?.experiments.slice().sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)) ?? [];
  const back = () => {
    setInitial(record?.operation);
    setInitialModel(record?.model);
    setSelected(undefined);
    setConfirmDelete(false);
    setError("");
  };
  const canDecide = record?.status === "awaitingDecision" || record?.status === "deferred";
  const remove = (id: string) => void perform("delete", () => api.remove(id), () => {
    setProject((current) => current && ({...current, experiments: current.experiments.filter((row) => row.id !== id)}));
    back();
  });
  const decideExperiment = (id: string, input: FuturesDecision) =>
    void perform("decide", async () => {
      const experiment = await api.decide(id, input);
      if (input.save_kind === "project_rule") {
        try {
          const list = await api.listDecisions();
          return { experiment, decisions: list.decisions, decisionsError: "" };
        } catch (reason) {
          if (isAuthFailure(reason)) throw reason;
          return { experiment, decisions: null, decisionsError: errorText(reason) };
        }
      }
      return { experiment, decisions: null, decisionsError: null };
    }, ({ experiment, decisions: nextDecisions, decisionsError: nextError }) => {
      update(experiment);
      if (nextDecisions) setDecisions(nextDecisions);
      if (nextError !== null) setDecisionsError(nextError);
    });
  const supersedeRule = (decisionId: string, body: SupersedeDecisionRequest): Promise<boolean> =>
    perform("supersede", () => api.supersedeDecision(decisionId, body), (updated) => {
      setDecisions((current) => [updated, ...current.filter((row) => row.id !== updated.id)]);
    });
  const deleteRule = (decisionId: string) =>
    void perform("deleteDecision", () => api.deleteDecision(decisionId), () => {
      setDecisions((current) => current.filter((row) => row.id !== decisionId));
    });

  const linkedDecision = record ? findLinkedDecision(decisions, record.id) : undefined;
  const linkedVersion = linkedDecision ? currentDecisionVersion(linkedDecision) : undefined;

  return (
    <Dialog className="futures-dialog" title="Explore consequences" onClose={onClose} showClose
      busy={pending !== null && pending !== "load" && pending !== "start"}>
      <div className="futures-scope"><Pill>Local simulation</Pill> Synthetic data only. No project code runs or changes.</div>
      {disconnected && <p role="status">The local service is unavailable. Reconnect to run or save an experiment.</p>}
      {pending === "load" && <p role="status">Loading experiments…</p>}
      {error && <div role="alert" className="futures-line"><span>{error}</span>
        <Button small disabled={busy} onClick={refresh}>Refresh</Button></div>}
      {project && !record && <>
        <div className="futures-line">
          <h3 tabIndex={-1} ref={marker}>Compare approaches</h3>
          <Button small tone="quiet" icon={<History size={14} aria-hidden />} onClick={() => historyHeading.current?.focus()}>
            Decision history
          </Button>
        </div>
        <Setup busy={busy} firstRequirement={firstRequirement} initial={initial} initialModel={initialModel} onPreview={(operation, model) =>
          void perform("preview", () => api.preview({operation, threadId, ...(model ? {model} : {})}), update)} />
        <section className="futures-history">
          <div className="futures-line">
            <h3 tabIndex={-1} ref={historyHeading}>Project history</h3>
            <Button small tone="quiet" disabled={busy} onClick={refresh}>Refresh</Button>
          </div>
          <p>Replays and decisions stay on this device.</p>
          <ProjectDecisions
            decisions={decisions}
            busy={busy}
            disconnected={disconnected}
            error={decisionsError}
            fallbackFocusRef={historyHeading}
            onSupersede={supersedeRule}
            onDelete={deleteRule}
          />
          {!history.length && <p>No saved experiments yet.</p>}
          {history.map((row) => {
            const rowDecision = findLinkedDecision(decisions, row.id);
            const rowVersion = rowDecision ? currentDecisionVersion(rowDecision) : undefined;
            const rowEvidence = rowVersion ? evidenceSummary(rowVersion) : undefined;
            return (
              <button className="futures-row" type="button" key={row.id} disabled={busy}
                onClick={() => void perform("inspect", () => api.inspect(row.id), update)}>
                <span>
                  <strong>{row.model?.label ?? fixtures[row.operation.fixture]}</strong> · {modes[row.operation.kind]}
                  <small>{new Date(row.updatedAt).toLocaleString()}</small>
                  {(row.decision?.save_kind || rowVersion) && (
                    <span className="futures-tags">
                      {row.decision?.save_kind === "project_rule" && <span className="futures-tag futures-tag-ink">Project rule</span>}
                      {row.decision?.save_kind === "example" && <span className="futures-tag futures-tag-muted">Example</span>}
                      {rowDecision && rowVersion && (
                        <span className="futures-tag futures-tag-muted">{versionBadgeText(rowDecision, rowVersion)}</span>
                      )}
                      {rowEvidence && (
                        <span className={`futures-tag futures-tag-${rowEvidence.tone}`}>Evidence: {rowEvidence.label}</span>
                      )}
                    </span>
                  )}
                </span>
                <span>{statuses[row.status]}</span>
              </button>
            );
          })}
        </section>
      </>}
      {project && record && <>
        <div className="futures-line">
          <Button small tone="quiet" disabled={busy} onClick={back} icon={<ArrowLeft size={14} aria-hidden />}>Experiments</Button>
          <span role="status" className={running ? "futures-running" : undefined}><Pill>{pending === "start" ? "Starting replay…" : statuses[record.status]}</Pill></span>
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
          <p>{previewExplanations[record.operation.kind]}</p>
          {record.operation.kind === "combine" && <>
            <strong>Selected requirements</strong>
            <ul aria-label="Selected requirements">{record.operation.behaviors.map((id) => <li key={id}>{behaviors[id]}</li>)}</ul>
          </>}
          <p>Up to 60 seconds. You can stop the replay.</p>
        </section>}
        <Report record={record} key={`report-${record.id}`} />
        {canDecide && record.operation.kind === "combine" &&
          <div><Button small disabled={busy} onClick={() => { revising.current = true; back(); }}>Revise requirements</Button></div>}
        {record.decision && (
          <section className="futures-recorded">
            <div className="futures-line">
              <p><strong>Saved choice</strong> · {record.decision.rule ?? choices[record.decision.choice]}</p>
              <div className="futures-tags">
                {record.decision.save_kind === "project_rule" && <span className="futures-tag futures-tag-ink">Project rule</span>}
                {record.decision.save_kind === "example" && <span className="futures-tag futures-tag-muted">Example</span>}
                {linkedDecision && linkedVersion && Number(linkedVersion.versionNum) > 1 && (
                  <span className="futures-tag futures-tag-muted">{versionBadgeText(linkedDecision, linkedVersion)}</span>
                )}
              </div>
            </div>
            {record.decision.save_kind === "project_rule" && (
              <small>
                Binding for later Team work
                {linkedDecision && linkedVersion && Number(linkedVersion.versionNum) > 1
                  ? ` · ${versionBadgeText(linkedDecision, linkedVersion)}`
                  : ""}
              </small>
            )}
            {record.decision.save_kind === "example" && (
              <small>Stays informational only. Does not bind later Team work.</small>
            )}
          </section>
        )}
        {canDecide && <Decision key={`choice-${record.id}`} record={record} busy={busy}
          decide={(input) => decideExperiment(record.id, input)} />}
        <Guidance record={record} />
        {record.report != null && <CopyBrief key={`brief-${record.id}-${record.updatedAt}`} record={record} />}
        {record.status === "proposed" && !running && <div className="futures-actions">
          <Button tone="primary" disabled={busy} onClick={() => void perform("start", () => api.start(record), update)}>Run replay</Button>
        </div>}
        {running && <div className="futures-actions">
          <Button small disabled={busy} onClick={() => void perform("inspect", () => api.inspect(record.id), update)}>Check status</Button>
          <Button small disabled={busy && pending !== "start"} onClick={() => void perform("cancel", () => api.cancel(record.id), update)}>Stop replay</Button>
        </div>}
        {!running && <div className="futures-line">
          {confirmDelete ? <>
            <span>Delete this experiment and its saved decision?</span>
            <div className="futures-actions">
              <Button ref={keepDeleteRef} small disabled={busy} onClick={() => {
                deleteFocusIntent.current = "delete";
                setConfirmDelete(false);
              }}>Keep</Button>
              <Button small tone="danger" disabled={busy} onClick={() => remove(record.id)}>Delete permanently</Button>
            </div>
          </> : <>
            <Button ref={deleteBtnRef} small tone="quiet" icon={<Trash2 size={14} aria-hidden />} disabled={busy}
              onClick={() => {
                deleteFocusIntent.current = "keep";
                setConfirmDelete(true);
              }}>Delete</Button>
            {(record.status === "proposed" || canDecide) &&
              <Button small tone="quiet" disabled={busy} onClick={() => void perform("cancel", () => api.cancel(record.id), update)}>Cancel experiment</Button>}
            {record.status !== "proposed" &&
              <Button small disabled={busy} onClick={() => void perform("preview", () => api.preview({operation: record.operation, threadId, ...(record.model ? {model: record.model} : {})}), update)}>Create new preview</Button>}
          </>}
        </div>}
      </>}
    </Dialog>
  );
}
