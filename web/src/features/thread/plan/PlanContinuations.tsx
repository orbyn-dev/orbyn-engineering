import { continuationSteps } from "../../../lib/planChecks";
import { StepCheckText } from "../session-plan/SessionPlanFields";
import { dependencyLabel } from "../../../lib/sessionPlanSteps";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Thread } from "../../../api/types";
import type { SessionPlanContinuation } from "../../../generated/SessionPlanContinuation";
import type { SessionPlanStep } from "../../../generated/SessionPlanStep";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { continueSessionPlan, readContinuations } from "../api";
import { getRememberedThreadMode, rememberInitialThreadMode } from "../crew/useComposerCrew";

interface Props {
  threadId: string;
  current: SessionPlanState;
  canWrite: boolean;
  onNavigate(): void;
}

export function PlanContinuations(props: Props) {
  const source = useWorkspace((state) => state.threads[props.threadId]);
  const terminal = useWorkspace((state) => state.engines.data?.some((engine) => engine.id === source?.engine && engine.tier === "terminal"));
  const failed = useWorkspace((state) => state.projects.error);
  const project = useVisibleProjects()?.find((item) => item.id === source?.project_id);
  if (!source || source.scratch || source.project_removed || failed || !project?.trusted) return null;
  return <Links key={JSON.stringify([source.id, project.id, props.current.revision])}
    {...props} canWrite={props.canWrite && !terminal} source={source} projectName={project.name} />;
}

function Links({ threadId, current, canWrite, onNavigate, source, projectName }: Props & { source: Thread; projectName: string }) {
  const read = useAsync(`plan-links:${threadId}`, (signal) => readContinuations(threadId, signal), { fresh: true });
  const [preview, setPreview] = useState(false);
  const [saving, setSaving] = useState(false);
  const [created, setCreated] = useState<SessionPlanContinuation | null>(null);
  const [failure, setFailure] = useState("");
  const pending = useRef(false);
  const dismiss = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    // Creation disables or replaces the focused submit button. Keep keyboard users
    // inside the preview without moving focus from a control they chose while waiting.
    const button = dismiss.current;
    if (saving || !(created || failure) || !button) return;
    const dialog = button.closest("dialog[open]");
    const active = document.activeElement;
    // WebKit can still report the disabled Create button before moving focus to body.
    if (dialog && (active === document.body || active === dialog || dialog.contains(active) && active?.matches(":disabled"))) {
      button.focus();
    }
  }, [created, failure, saving]);
  const opener = useRef<{ button: HTMLButtonElement; parent: HTMLDialogElement | null } | null>(null);
  useLayoutEffect(() => {
    if (preview || !opener.current) return;
    // WebKit can leave pointer focus on the outer dialog. Saving can remove the button.
    const { button, parent } = opener.current;
    opener.current = null;
    if (parent?.open) (button.isConnected ? button : parent).focus({ preventScroll: true });
  }, [preview]);
  const { plan, revision } = current;
  const eligible = canWrite && plan && !source.lifecycle?.archived_at && !source.lifecycle?.parent_thread_id && source.engine !== "terminal";
  if (read.status === "error") return <p role="alert">Couldn’t load linked sessions. <Button small onClick={read.reload}>Retry links</Button></p>;
  if (read.status !== "ready") return null;
  const links = read.data;
  const exists = links.some((link) => link.source_thread_id === threadId && link.source_plan_id === plan?.id && link.source_revision === revision);
  const create = async () => {
    if (!plan || !eligible || exists || pending.current) return;
    pending.current = true;
    setSaving(true);
    try {
      const link = await continueSessionPlan(threadId, { plan_id: plan.id, expected_revision: revision });
      if (link.source_thread_id !== threadId || link.source_plan_id !== plan.id || link.source_revision !== revision
        || !link.target_thread_id || link.target_thread_id === threadId || link.target_plan_id === plan.id) {
        setFailure("Couldn’t verify the linked session. Reopen Session to check before trying again.");
        return;
      }
      if (getRememberedThreadMode(link.target_thread_id) === null) rememberInitialThreadMode(link.target_thread_id, "solo");
      read.setData([link, ...links]);
      setCreated(link);
      void useWorkspace.getState().refreshThreads(source.project_id);
    } catch (error) {
      const problem = toFailure(error);
      setFailure(problem.status === 409 ? "The plan or linked session changed. Reopen Session to review the latest revision."
        : problem.status === 403 ? "Open this session in the desktop app with access to this project."
        : problem.status === 400 || problem.status === 404 ? problem.message
        : "Couldn’t confirm creation. Reopen Session to check for a linked session before trying again.");
    } finally {
      pending.current = false;
      setSaving(false);
    }
  };
  const close = () => setPreview(false);
  return <>
    {!preview && failure && <p role="alert">{failure}</p>}
    {eligible && !exists && !failure && <Button small onClick={(event) => {
      opener.current = { button: event.currentTarget, parent: event.currentTarget.closest("dialog") };
      setPreview(true);
    }}>Continue in new session…</Button>}
    {links.map((link) => {
      const inbound = link.target_thread_id === threadId;
      if (!inbound && link.source_thread_id !== threadId) return null;
      const other = inbound ? link.source_thread_id : link.target_thread_id;
      return <div className="sp-line" key={link.target_thread_id}>
        <span>{inbound ? "Continued from" : "Continued in"}</span>
        <OpenSession sourceId={threadId} id={other} projectId={source.project_id} onNavigate={onNavigate} />
        <span className="sp-note">Revision {link.source_revision}</span>
      </div>;
    })}
    {preview && eligible && plan && <Dialog className="session-plan" title="Continue in new session" busy={saving} onClose={close}
      footer={created ? <><Button ref={dismiss} onClick={close}>Done</Button>
        <OpenSession sourceId={threadId} id={created.target_thread_id} projectId={source.project_id} onNavigate={onNavigate} receipt /></>
        : <><Button ref={dismiss} disabled={saving} data-dialog-focus onClick={close}>Cancel</Button>
          <Button tone="primary" busy={saving} disabled={Boolean(failure) || exists} onClick={() => void create()}>Create linked session</Button></>}>
      {created ? <p role="status">Linked session created. No work started.</p> : <>
        <strong>{plan.title} · Revision {revision}</strong>
        <p>From {source.title}</p>
        <p>New Solo session · {projectName} · {source.engine} · Supervised</p>
        <p>Starts fresh in the project folder; messages, worktree changes, and active Crew tasks stay in this session.</p>
        <ContinuationChecklist steps={plan.steps} />
        <details><summary>Plan text and constraints</summary>
          <div className="sp-source">{plan.markdown}</div>
          <div className="sp-source"><strong>Constraints</strong><br />{plan.constraints || "None"}</div>
        </details>
        <p className="sp-note">Later edits stay separate and nothing runs until you send a message.</p>
        {failure && <p role="alert">{failure}</p>}
      </>}
    </Dialog>}
  </>;
}

function ContinuationChecklist({ steps }: { steps: SessionPlanStep[] }) {
  const copied = continuationSteps(steps);
  const complete = copied.filter((step) => step.completed).length;
  const marked = new Set(steps.filter((step) => step.completed).map((step) => step.id));
  const withNotes = new Set(steps.filter((step) => step.evidence?.trim()).map((step) => step.id));
  const reopened = marked.size - complete;
  return <>
    <p>{complete} of {copied.length} steps marked complete · {copied.length - complete} remaining
      {reopened > 0 && ` · ${reopened} ${reopened === 1 ? "reopens" : "reopen"}`}</p>
    <p className="sp-note">Progress carries over without verifying results.{withNotes.size > 0 && " Evidence notes stay here."}</p>
    {copied.length > 0 && <ol>{copied.map((step) => {
      const reopens = !step.completed && marked.has(step.id);
      return <li key={step.id}>
        <span>{step.title} · {step.completed ? "Complete" : reopens ? "Reopens" : "Open"}</span>
        {reopens && <div className="sp-note">{withNotes.has(step.id)
          ? "Its private evidence note stays in this session." : "A prerequisite reopens."}</div>}
        {!!step.depends_on?.length && <div className="sp-note">{dependencyLabel(copied, step)}</div>}
        <StepCheckText step={step} hideEvidence />
      </li>;
    })}</ol>}
  </>;
}

// Resolve only on explicit navigation. Never follow a missing or moved thread, or a late answer after closing.
function OpenSession({ sourceId, id, projectId, onNavigate, receipt }: {
  sourceId: string; id: string; projectId: string; onNavigate(): void; receipt?: boolean;
}) {
  const known = useWorkspace((state) => state.threads[id]);
  const live = useRef(true);
  const [waiting, setWaiting] = useState(false);
  const [failed, setFailed] = useState(false);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
  const open = async () => {
    setWaiting(true);
    const links = await readContinuations(sourceId).catch(() => null);
    if (!live.current) return;
    const linked = links?.some((link) =>
      (link.source_thread_id === sourceId && link.target_thread_id === id) ||
      (link.target_thread_id === sourceId && link.source_thread_id === id));
    if (!linked) {
      setFailed(true);
      setWaiting(false);
      return;
    }
    await useWorkspace.getState().refreshThread(id);
    if (!live.current) return;
    setWaiting(false);
    const state = useWorkspace.getState();
    const target = state.threads[id];
    if (state.threads[sourceId]?.project_id !== projectId || state.missingThreads[id] || !target || target.project_id !== projectId || target.project_removed || target.scratch ||
        state.projects.error || !state.projects.data?.some((project) => project.id === projectId && project.trusted)) {
      setFailed(true);
      return;
    }
    onNavigate();
    navigate({ name: "thread", id });
  };
  return <>
    <Button small={!receipt} tone={receipt ? "primary" : "quiet"} busy={waiting} onClick={() => void open()}>
      {receipt || !known || known.project_id !== projectId ? "Open linked session" : known.title}
    </Button>
    {failed && <span role="alert">This session is unavailable in this project. Try opening it again.</span>}
  </>;
}
