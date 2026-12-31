import type { usePullChecks } from "./usePullChecks";
import { allows, PullHost, scopedHost } from "./pullHost";
import { ProviderNotice } from "./ProviderNotice";
import { Check, CircleDashed, ExternalLink, Pencil, Plus, X } from "lucide-react";
import { useContext, useEffect, useRef, useState, type ReactNode } from "react";
import type { PullCheck, PullRequest, PullRequestDetail } from "../../../api/types";
import { topics } from "../../../lib/dataRefresh";
import { pullChanged } from "../model/pullTopics";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { copyText } from "../../../product/ui/copyText";
import { Loading } from "../../../product/ui/states";
import { Button, IconButton, Pill } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Presence } from "../../../ui/Presence";
import { Markdown } from "../../content";
import { pullsApi, pullsIn } from "../api";
import { fixCheckInThread } from "./fixCheckThread";
import { repoPart, usePullRepo } from "./pullRepo";
import { PeopleMenu } from "./sections/PeopleMenu";

const checkIcon = (check: PullCheck) =>
  check.state === "pass" ? (
    <Check size={14} className="tone-success" role="img" aria-label="Passing" />
  ) : check.state === "fail" ? (
    <X size={14} className="tone-danger" role="img" aria-label="Failing" />
  ) : (
    <CircleDashed size={14} className="tone-warn" role="img" aria-label="Pending" />
  );

/** The workflow run ID a GitHub Actions check's URL names, if any. */
export const actionRunId = (check: PullCheck): number | null => {
  const run = /\/actions\/runs\/(\d+)/.exec(check.url ?? "");
  return run ? Number(run[1]) : null;
};

/** A fork's workflow waits for approval on a run named only by its link. */
const waitingRun = (check: PullCheck): number | null =>
  check.state === "pending" && /approv/i.test(check.description ?? "") ? actionRunId(check) : null;

export function Checks({ projectId, number, pull, shared }: {
  projectId: string; number: number; pull?: PullRequest; shared?: ReturnType<typeof usePullChecks>;
}) {
  const detail = useContext(PullHost);
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const own = useAsync(`pull-checks:${projectId}${repoPart(repoId)}:${number}`, (signal) => api.checks(projectId, number, signal), { enabled: !shared, keep: true, refreshOn: pullChanged(projectId, number) });
  const checks = shared ?? own;
  const forges = useAsync("pulls:forges", (signal) => pullsApi.forges(signal), { refreshOn: topics("forges") });
  const pushToast = useUi((state) => state.pushToast);
  const engines = useWorkspace((state) => state.engines.data);
  const refreshAll = useWorkspace((state) => state.refreshAll);
  const [rerunning, setRerunning] = useState<string | null>(null);
  const [confirmRerun, setConfirmRerun] = useState<PullCheck | null>(null);
  const [fixing, setFixing] = useState<string | null>(null);
  const [openCheck, setOpenCheck] = useState<string | null>(null);
  const [logState, setLogState] = useState<
    | { key: string; status: "loading" }
    | { key: string; status: "ready"; log: string }
    | { key: string; status: "error"; message: string }
    | null
  >(null);
  const logAbortRef = useRef<AbortController | null>(null);
  const logSeqRef = useRef(0);
  useEffect(() => {
    logAbortRef.current?.abort();
    logAbortRef.current = null;
    logSeqRef.current += 1;
    setOpenCheck(null);
    setLogState(null);
  }, [projectId, number, repoId]);
  useEffect(() => () => logAbortRef.current?.abort(), []);
  if (checks.error) return <ProviderNotice section="Checks" error={checks.error} retry={checks.reload} />;
  if (!checks.data) return <Loading label="Loading checks" />;
  if (!checks.data.length) {
    return (
      <section className="pull-section pull-card">
        <h3>Checks</h3>
        <p className="muted">
          {scopedHost(detail) ? "No checks" : "No checks reported for this pull request."}
        </p>
      </section>
    );
  }
  const canViewLog = (check: PullCheck) => check.state === "fail" && (scopedHost(detail)
    ? !!check.action_selector && check.can_view_log === true : actionRunId(check) !== null);
  const checkKey = (check: PullCheck) => check.action_selector ?? `${check.workflow ?? ""}:${check.name}`;
  const loadLog = async (check: PullCheck, key: string) => {
    logAbortRef.current?.abort();
    const controller = new AbortController();
    logAbortRef.current = controller;
    const seq = ++logSeqRef.current;
    setOpenCheck(key);
    setLogState({ key, status: "loading" });
    try {
      const result = await api.checkLog(projectId, number, check.action_selector ?? check.name, controller.signal);
      if (controller.signal.aborted || logSeqRef.current !== seq) return;
      setLogState({ key, status: "ready", log: result.log });
    } catch (failure) {
      if (controller.signal.aborted || logSeqRef.current !== seq) return;
      setLogState({ key, status: "error", message: toFailure(failure).message });
    }
  };
  const toggleLog = (check: PullCheck, key: string) => {
    if (openCheck === key) {
      logAbortRef.current?.abort();
      logAbortRef.current = null;
      logSeqRef.current += 1;
      setOpenCheck(null);
      setLogState(null);
      return;
    }
    void loadLog(check, key);
  };
  const openLogCheck = openCheck
    ? checks.data.find((check) => checkKey(check) === openCheck && canViewLog(check)) ?? null
    : null;
  const withoutForgeToken = forges.status === "ready" && !forges.data.some((one) => one.signed_in);
  const approve = (run: number) => {
    api.approveWorkflow(projectId, run).then(
      () => {
        pushToast("Workflow approved");
        checks.reload();
      },
      (failure: unknown) => pushToast(`Couldn't approve it. ${toFailure(failure).message}`),
    );
  };
  const rerun = async (check: PullCheck) => {
    setRerunning(check.name);
    try {
      await api.rerunCheck(projectId, number, check.action_selector ?? check.name);
      pushToast("Re-run started");
      checks.reload();
    } catch (failure) {
      pushToast(`Couldn't re-run it. ${toFailure(failure).message}`);
    } finally {
      setRerunning(null);
    }
  };
  const fix = async (check: PullCheck) => {
    setFixing(check.name);
    try {
      await fixCheckInThread({ projectId, repoId, number, pullTitle: pull?.title, check, engines, refreshAll, pushToast });
    } finally {
      setFixing(null);
    }
  };
  return (
    <section className="pull-section pull-card">
      <h3>Checks</h3>
      <ul className="pull-checks">
        {checks.data.map((check) => {
          const key = checkKey(check);
          const run = scopedHost(detail) ? null : waitingRun(check);
          const canRerun = scopedHost(detail)
            ? detail?.forge === "forgejo" && !!check.action_selector && check.can_rerun === true && check.state === "fail"
            : canViewLog(check);
          const isLogOpen = openCheck === key;
          return (
            <li key={key}>
              {checkIcon(check)}
              <span>{check.name}{check.blocking === false ? " (optional)" : ""}</span>
              {check.description ? <small className="muted">{check.description}</small> : null}
              {check.url && (!scopedHost(detail) || /^https:\/\//i.test(check.url)) ? (
                <a href={check.url} target="_blank" rel="noreferrer" aria-label={`Open ${check.name}`}>
                  <ExternalLink size={12} aria-hidden />
                </a>
              ) : null}
              {run !== null ? (
                <Button small aria-label={`Approve workflow: ${check.name}`} onClick={() => approve(run)}>
                  Approve workflow
                </Button>
              ) : null}
              {canViewLog(check) ? (
                <Button
                  small
                  aria-expanded={isLogOpen}
                  aria-label={`${isLogOpen ? "Hide log" : "View log"}: ${check.name}`}
                  onClick={() => toggleLog(check, key)}
                >
                  {isLogOpen ? "Hide log" : "View log"}
                </Button>
              ) : null}
              {canRerun ? (
                <Button
                  small
                  aria-label={`Re-run ${check.name}`}
                  disabled={withoutForgeToken || rerunning === check.name}
                  title={withoutForgeToken ? "Sign in to the forge to re-run checks" : undefined}
                  onClick={() => setConfirmRerun(check)}
                >
                  Re-run
                </Button>
              ) : null}
              {check.state === "fail" ? (
                <Button
                  small
                  aria-label={`Fix in a thread: ${check.name}`}
                  disabled={fixing === check.name}
                  onClick={() => void fix(check)}
                >
                  Fix in a thread
                </Button>
              ) : null}
            </li>
          );
        })}
      </ul>
      {openLogCheck && logState && logState.key === openCheck ? (
        <div className="pull-check-pane">
          <div className="pull-check-pane-head">
            <span className="pull-check-pane-title">{openLogCheck.name}</span>
            <span className="tone-danger">Failed</span>
            {logState.status === "ready" ? (
              <Button small onClick={() => void copyText(logState.log, "Log copied")}>
                Copy log
              </Button>
            ) : null}
          </div>
          {logState.status === "loading" ? (
            <Loading label={`Loading ${openLogCheck.name} log`} rows={2} />
          ) : logState.status === "error" ? (
            <div className="pull-check-pane-error" role="alert">
              <span>{logState.message}</span>
              <Button small onClick={() => void loadLog(openLogCheck, openCheck!)}>
                Try again
              </Button>
            </div>
          ) : (
            <div className="pull-check-log-frame">
              <pre className="pull-check-log" tabIndex={0} aria-label={`${openLogCheck.name} log`}>
                {logState.log || "No failed log output."}
              </pre>
            </div>
          )}
        </div>
      ) : null}
      {confirmRerun ? (
        <ConfirmDialog
          title={`Re-run ${confirmRerun.name}?`}
          confirmLabel="Re-run"
          cancelFocus
          onClose={() => setConfirmRerun(null)}
          onConfirm={() => rerun(confirmRerun)}
        >
          {detail?.forge === "forgejo" ? <p>Forgejo will also re-run jobs that depend on {confirmRerun.name}.</p>
            : <p>Re-run the failed jobs of {confirmRerun.name} on the forge?</p>}
        </ConfirmDialog>
      ) : null}
    </section>
  );
}

/** Reviewers or labels: what's set, and a search over what the forge offers. */
export function PullPeople({ projectId, current, reload }: {
  projectId: string; current: PullRequestDetail; reload(): void;
}) {
  const api = pullsIn(usePullRepo());
  const { pull } = current;
  const number = pull.number;
  return <>
    <People
      title="Reviewers"
      chosen={current.reviewers}
      refreshTopic={`pull-people:${projectId}`}
      load={(signal) => api.reviewerCandidates(projectId, signal)}
      save={(add, remove) => api.setReviewers(projectId, number, add, remove).then(reload)}
    />

    <People
      title="Labels"
      chosen={pull.labels}
      refreshTopic={`pull-people:${projectId}`}
      load={(signal) => api.labelCandidates(projectId, signal)}
      save={(add, remove) => api.setLabels(projectId, number, add, remove).then(reload)}
    />
  </>;
}

export function People({
  title,
  chosen,
  load,
  save,
  refreshTopic,
}: {
  title: string;
  /** The service topic that says the candidates changed. */
  refreshTopic?: string;
  chosen: string[];
  load(signal: AbortSignal): Promise<{ name: string }[]>;
  save(add: string[], remove: string[]): Promise<void>;
}) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const editable = allows(useContext(PullHost), title.toLowerCase());
  const candidates = useAsync(`pull-${title}${repoPart(usePullRepo())}:${refreshTopic ?? ""}`, load, { enabled: editable, refreshOn: refreshTopic ? topics(refreshTopic) : undefined });
  const pushToast = useUi((state) => state.pushToast);
  useEffect(() => {
    if (!editable) setMenu(null);
  }, [editable]);
  const change = (add: string[], remove: string[]) => {
    save(add, remove).catch((failure: unknown) => pushToast(`Couldn't change that. ${toFailure(failure).message}`));
  };
  return (
    <div className="pull-people pull-card">
      <span className="pull-card-title">{title}</span>
      {chosen.map((name) => (
        <Pill key={name}>{name}</Pill>
      ))}
      {editable ? <IconButton
        ref={triggerRef}
        label={`Change ${title.toLowerCase()}`}
        aria-haspopup="menu"
        aria-expanded={menu !== null}
        onClick={(event) => {
          if (menu) {
            setMenu(null);
            return;
          }
          const rect = event.currentTarget.getBoundingClientRect();
          setMenu({ x: rect.left, y: rect.bottom + 4 });
        }}
      >
        <Plus size={14} aria-hidden />
      </IconButton> : null}
      <Presence>
        {editable && menu ? (
          <PeopleMenu
            x={menu.x}
            y={menu.y}
            trigger={triggerRef.current}
            title={title}
            chosen={chosen}
            state={candidates}
            onRetry={() => void candidates.reload()}
            onToggle={(name, selected) => (selected ? change([], [name]) : change([name], []))}
            onClose={() => setMenu(null)}
          />
        ) : null}
      </Presence>
    </div>
  );
}

export function Description({
  detail,
  projectId,
  heading,
  onSave,
}: {
  detail: PullRequestDetail;
  projectId: string;
  heading?: ReactNode;
  onSave(body: string): Promise<void>;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const saving = useRef(false);
  const area = useRef<HTMLTextAreaElement>(null);
  const editBtn = useRef<HTMLButtonElement>(null);
  const wasOpen = useRef(false);
  const open = draft !== null;
  useEffect(() => {
    if (open) { wasOpen.current = true; area.current?.focus(); }
    else if (wasOpen.current) {
      wasOpen.current = false;
      if (!document.activeElement || document.activeElement === document.body) editBtn.current?.focus();
    }
  }, [open]);
  const cancel = () => { if (!busy && !saving.current) setDraft(null); };
  const save = async () => {
    if (draft === null || saving.current) return;
    saving.current = true;
    setBusy(true);
    try { await onSave(draft); setDraft(null); } catch { /* keep draft open */ }
    finally { saving.current = false; setBusy(false); }
  };
  if (draft !== null) {
    return (
      <div className="pull-section" onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); cancel(); } }}>
        {heading ? <div className="pull-summary-header">{heading}</div> : null}
        <textarea ref={area} aria-label="Description" rows={6} value={draft} disabled={busy} onChange={(event) => setDraft(event.target.value)} />
        <div className="pull-form-actions">
          <Button small disabled={busy} onClick={cancel}>
            Cancel
          </Button>
          <Button small tone="primary" busy={busy} onClick={() => void save()}>
            Save description
          </Button>
        </div>
      </div>
    );
  }
  const edit = (
    <IconButton ref={editBtn} label="Edit description" onClick={() => setDraft(detail.body)}>
      <Pencil size={14} aria-hidden />
    </IconButton>
  );
  if (heading !== undefined) {
    return (
      <>
        <div className="pull-summary-header">
          {heading}
          {edit}
        </div>
        {detail.body ? <Markdown text={detail.body} projectId={projectId} /> : <p className="muted">No description provided.</p>}
      </>
    );
  }
  return (
    <>
      {detail.body ? <Markdown text={detail.body} projectId={projectId} /> : <p className="muted">No description provided.</p>}
      {edit}
    </>
  );
}
