import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { readAssignments } from "../../../api/endpoints/threads";
import { blockedHelp, dependencyLabel, ready } from "../../../lib/sessionPlanSteps";
import type { StepWatch } from "../../../generated/StepWatch";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection, useCrewFlag } from "../../../product/state/connection";
import { navigate, routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, LinkButton } from "../../../ui/controls";
import { StartCrewDialog } from "../brief/StartCrewDialog";
import { refreshNeedsYou } from "../needsyou/useNeedsYou";
import { stepWatchApi } from "./api";
import { StepWatchSetup } from "./StepWatchSetup";
import { refreshStepWatches } from "./useStepWatches";
import "./stepWatch.css";

const statuses: Record<string, string> = {
  waiting: "Waiting for checks", pending: "Checks running", failing: "Checks failed",
  passing: "Checks passed", closed: "PR closed", stopped: "Watch stopped", superseded: "Watch superseded",
};
const coverage: Record<string, string> = {
  limited: "Check details unavailable", offline: "Unable to reach the host", degraded: "Repeated checks failed to load",
  stale: "Plan changed", revoked: "Access revoked", paused: "Checking paused. Pull request polling is off.",
};
const checkStates: Record<string, string> = { fail: "Failed", pass: "Passed", pending: "Running", neutral: "Neutral" };

/** A secondary checkout is registered under its parent project, never as a workspace project. */
function SecondaryName({ project, repo }: { project: string; repo: string }) {
  const read = useAsync(`pull-project-repos:${project}:true`, (signal) => pullsApi.projectRepos(project, signal));
  return <>{read.data?.find((item) => !item.primary && item.id === repo)?.name ?? "Secondary repository"}</>;
}

function WatchTime({ value }: { value: string }) {
  const date = new Date(value);
  const today = date.toDateString() === new Date().toDateString();
  return <time dateTime={value} title={date.toLocaleString()}>
    {date.toLocaleString(undefined, { dateStyle: today ? undefined : "short", timeStyle: "short" })}
  </time>;
}

function evidenceUrl(url: string | null) {
  if (!url) return null;
  try {
    const parsed = new URL(url);
    return parsed.protocol === "https:" && !parsed.username && !parsed.password ? parsed.href : null;
  } catch { return null; }
}

function changed() {
  return new ApiFailure("watch_changed", "Checks or the plan changed. Review the latest watch before starting Crew.", 409);
}

const assigned = "This step already has an active Crew task. Open the session to view it.";
const rebind = "The plan changed. Close this preview and rebind the step.";

function sameTarget(latest: StepWatch, watch: StepWatch) {
  return latest.id === watch.id && latest.head === watch.head && latest.project_id === watch.project_id &&
    latest.repo_id === watch.repo_id && latest.number === watch.number && latest.thread_id === watch.thread_id &&
    latest.step?.plan_id === watch.step?.plan_id && latest.step?.revision === watch.step?.revision &&
    latest.step?.step_id === watch.step?.step_id && latest.step?.source_thread_id === watch.step?.source_thread_id;
}

/** Check the evidence both when opening the preview and when the person acts on it. */
async function verify(watch: StepWatch) {
  if (!watch.head || !/^[a-f0-9]{40,64}$/i.test(watch.head)) throw changed();
  const latest = await stepWatchApi.review(watch, { id: watch.id, head: watch.head });
  if (!sameTarget(latest, watch) || !latest.active || latest.status !== "failing" || latest.coverage !== "current") throw changed();
}

async function reviewPlan(watch: StepWatch) {
  await verify(watch);
  if (!watch.step) return null;
  const ref = watch.step;
  const state = await stepWatchApi.plan(watch.thread_id);
  const plan = state.plan;
  const step = plan?.steps.find((item) => item.id === ref.step_id);
  if (ref.source_thread_id !== watch.thread_id || state.revision !== ref.revision || plan?.id !== ref.plan_id ||
    !step || step.completed) {
    throw new ApiFailure("session_plan_conflict", "The plan changed. Rebind the step before starting Crew.", 409);
  }
  if (!ready(plan.steps, step)) {
    throw new ApiFailure("step_blocked", `${dependencyLabel(plan.steps, step)}. ${blockedHelp}`, 409);
  }
  const assignments = await readAssignments(watch.thread_id);
  if (assignments.some((row) => row.active && row.plan_id === ref.plan_id && row.step_id === ref.step_id)) {
    throw new ApiFailure("task_busy", assigned, 409);
  }
  return { title: step.title, acceptance: step.acceptance, constraints: plan.constraints };
}

const ACTION_SELECTOR = 'button:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])';

function isUsableControl(element: HTMLElement | null): element is HTMLElement {
  return Boolean(element && element.isConnected && !element.matches(":disabled") && !element.closest("[inert], [hidden]"));
}

function focusStillAt(card: HTMLElement | null, origin: HTMLElement | null): boolean {
  const active = document.activeElement;
  return (
    active === null ||
    active === document.body ||
    active === document.documentElement ||
    (card !== null && active === card) ||
    (origin !== null && active === origin)
  );
}

export function StepWatchCard({ watch, inThread = false, onStopSuccess }: {
  watch: StepWatch;
  inThread?: boolean;
  onStopSuccess?(): void;
}) {
  const [editing, setEditing] = useState(false);
  const cardRef = useRef<HTMLElement>(null);
  const reviewRef = useRef<HTMLButtonElement>(null);
  const rebindRef = useRef<HTMLButtonElement>(null);
  const stopRef = useRef<HTMLButtonElement>(null);
  const actionsRef = useRef<HTMLDivElement>(null);
  const pendingFocusRef = useRef<"rebind" | "review" | "stop" | null>(null);
  const previewNeighborsRef = useRef<{ next: Element | null; prev: Element | null }>({ next: null, prev: null });
  const focusWatchCleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => () => { focusWatchCleanupRef.current?.(); }, []);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [blockedKey, setBlockedKey] = useState<string | null>(null);
  const [preview, setPreview] = useState<{ watch: StepWatch; plan: Awaited<ReturnType<typeof reviewPlan>> } | null>(null);
  const targetKey = `${watch.id}|${watch.head ?? ""}|${watch.status}|${watch.coverage}|${watch.step?.plan_id ?? ""}|${watch.step?.revision ?? ""}|${watch.step?.step_id ?? ""}`;
  const handoffBlocked = blockedKey === targetKey && error !== "";
  const projects = useWorkspace((state) => state.projects);
  const project = projects.data?.find((item) => item.id === watch.project_id);
  const remote = useConnection((state) => state.remote);
  const enabled = useCrewFlag();
  const toast = useUi((state) => state.pushToast);
  const canReview = enabled && project?.trusted && !projects.error && watch.status === "failing" &&
    watch.coverage === "current" && !!watch.head && watch.repo_id === watch.project_id;
  const note = coverage[watch.coverage];
  const visible = watch.checks.filter((check) => check.state === "fail" || check.state === "pending");
  const checks = visible.length ? visible : watch.checks;

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending || editing || busy || preview) return;
    pendingFocusRef.current = null;
    const origin = pending === "review" ? reviewRef.current : pending === "stop" ? stopRef.current : rebindRef.current;
    if (!focusStillAt(cardRef.current, origin)) return;
    const firstAction = () => actionsRef.current?.querySelector<HTMLElement>(ACTION_SELECTOR) ?? null;
    let target: HTMLElement | null = null;
    if (pending === "review") {
      if (!inThread && handoffBlocked) {
        target = actionsRef.current?.querySelector<HTMLAnchorElement>("a[href]") ?? null;
      }
      if (!isUsableControl(target)) {
        target = isUsableControl(reviewRef.current) ? reviewRef.current : firstAction();
      }
    } else if (pending === "stop") {
      target = isUsableControl(stopRef.current) ? stopRef.current : firstAction();
    } else {
      target = isUsableControl(rebindRef.current) ? rebindRef.current : firstAction();
    }
    target?.focus({ preventScroll: true });
    target?.scrollIntoView?.({ block: "nearest" });
  }, [editing, busy, preview, handoffBlocked, inThread, watch.active, watch.coverage, canReview]);

  const restoreAfterPreview = () => {
    if (isUsableControl(reviewRef.current)) return reviewRef.current;
    if (isUsableControl(rebindRef.current)) return rebindRef.current;
    const action = actionsRef.current?.querySelector<HTMLElement>(ACTION_SELECTOR) ?? null;
    if (isUsableControl(action)) return action;
    const row = cardRef.current?.closest<HTMLElement>("[data-request-id], .pr-row");
    const candidates = [
      row?.nextElementSibling ?? previewNeighborsRef.current.next,
      row?.previousElementSibling ?? previewNeighborsRef.current.prev,
    ];
    for (const candidate of candidates) {
      if (candidate instanceof HTMLElement && candidate.isConnected) {
        return candidate.querySelector<HTMLElement>(ACTION_SELECTOR) ?? candidate;
      }
    }
    return null;
  };

  const run = async (action: "stop" | "review") => {
    if (busy) return;
    const card = cardRef.current;
    const trigger = action === "review" ? reviewRef.current : stopRef.current;
    const activeAtStart = document.activeElement;
    const startedWithFocus =
      activeAtStart !== null &&
      (activeAtStart === trigger || (card !== null && card.contains(activeAtStart)));
    let movedAway = false;
    const onFocusIn = (event: FocusEvent) => {
      const node = event.target;
      if (node instanceof Node && node !== trigger && node !== card) movedAway = true;
    };
    focusWatchCleanupRef.current?.();
    if (startedWithFocus) {
      document.addEventListener("focusin", onFocusIn, true);
      focusWatchCleanupRef.current = () => {
        document.removeEventListener("focusin", onFocusIn, true);
        focusWatchCleanupRef.current = null;
      };
    }
    setBusy(true);
    setError("");
    setBlockedKey(null);
    let openedPreview = false;
    let stoppedOk = false;
    try {
      if (action === "stop") {
        await stepWatchApi.stop(watch);
        stoppedOk = true;
      } else {
        const plan = await reviewPlan(watch);
        const row = cardRef.current?.closest<HTMLElement>("[data-request-id], .pr-row");
        previewNeighborsRef.current = {
          next: row?.nextElementSibling ?? null,
          prev: row?.previousElementSibling ?? null,
        };
        setPreview({ watch, plan });
        openedPreview = true;
      }
    } catch (failure) {
      const parsed = toFailure(failure);
      setError(parsed.message);
      if (action === "review" && (parsed.code === "step_blocked" || parsed.code === "task_busy")) {
        setBlockedKey(targetKey);
      }
    } finally {
      const stillHere = startedWithFocus && !movedAway && focusStillAt(cardRef.current, trigger);
      focusWatchCleanupRef.current?.();
      if (!openedPreview && stillHere) {
        pendingFocusRef.current = action;
        if (stoppedOk) onStopSuccess?.();
      }
      setBusy(false);
      refreshStepWatches();
      refreshNeedsYou();
    }
  };
  const watchLabel = watch.status === "superseded"
    ? `Superseded watched checks for PR #${watch.number}${watch.coverage !== "revoked" && watch.head ? ` (${watch.head.slice(0, 7)})` : ""}`
    : `Watched checks for PR #${watch.number}`;
  return <article ref={cardRef} className="sw-box" aria-label={watchLabel} data-status={watch.status} data-coverage={watch.coverage}>
    <header>
      <strong>{note || statuses[watch.status] || "Check details unavailable"}</strong>
      <span>{watch.repo_id === watch.project_id ? project?.name ?? "Primary repository" :
        <SecondaryName key={watch.project_id} project={watch.project_id} repo={watch.repo_id} />} · PR #{watch.number}{watch.coverage !== "revoked" && watch.head && <> · <code>{watch.head.slice(0, 7)}</code></>}</span>
    </header>
    {watch.step && <b>{watch.step_title || "Plan step"} · Revision {watch.step.revision}</b>}
    {note && watch.last_checked_at && <span>Last known result · {statuses[watch.status]}</span>}
    {watch.coverage !== "revoked" && checks.length > 0 && <ul>
      {checks.map((check, index) => {
        const url = evidenceUrl(check.url);
        return <li key={index}>
          <span>{check.workflow && `${check.workflow} / `}{check.name} · {checkStates[check.state] ?? "Unknown"}</span>
          {url && <a href={url} target="_blank" rel="noreferrer" aria-label={`View check: ${check.name}`}>View check</a>}
        </li>;
      })}
    </ul>}
    <span>{watch.device} · {watch.last_checked_at
      ? <>Last checked <WatchTime value={watch.last_checked_at} /></>
      : "No successful check yet"}</span>
    {!inThread && watch.failed_at && <span>Failed <WatchTime value={watch.failed_at} />
      {watch.recovered_at && <> · Recovered <WatchTime value={watch.recovered_at} /></>}
    </span>}
    {watch.active && watch.status === "failing" && watch.repo_id !== watch.project_id &&
      <span>Open this repository as the primary project to review a fix with Crew.</span>}
    {error && <span role="alert">{error}</span>}
    {editing && watch.active ? <StepWatchSetup target={watch} close={(_reason, restore = true) => { if (restore) pendingFocusRef.current = "rebind"; setEditing(false); }} /> :
      <div ref={actionsRef} className="sw-actions">
        {!inThread && handoffBlocked && (
          <LinkButton small tone="primary" href={routeHref({ name: "thread", id: watch.thread_id })} aria-label={`Open session for PR #${watch.number}`}>Open session</LinkButton>
        )}
        {watch.active && !remote && <>
          {canReview && <Button ref={reviewRef} small tone={handoffBlocked ? "secondary" : "primary"} disabled={busy} aria-label={`Review fix with Crew for PR #${watch.number}`} onClick={() => void run("review")}>Review fix with Crew</Button>}
          {watch.coverage === "stale" && <Button ref={rebindRef} small disabled={busy} aria-label={`Rebind step for PR #${watch.number}`} onClick={() => setEditing(true)}>Rebind step</Button>}
          <Button ref={stopRef} small tone="quiet" disabled={busy} aria-label={`Stop watching PR #${watch.number}`} onClick={() => void run("stop")}>Stop watching</Button>
        </>}
        {!inThread && !handoffBlocked && <a href={routeHref({ name: "thread", id: watch.thread_id })} aria-label={`Open session for PR #${watch.number}`}>Open session</a>}
      </div>}
    {preview && canReview && !remote && watch.active && sameTarget(preview.watch, watch) &&
      preview.watch.head && project && <StartCrewDialog project={project} fallbackFocus={restoreAfterPreview} onClose={() => {
        setPreview(null);
        refreshStepWatches();
        refreshNeedsYou();
      }}
      review={{ number: preview.watch.number, head: preview.watch.head, verify: async () => { await reviewPlan(preview.watch); } }}
      handoff={preview.watch.step && preview.plan ? {
        reference: preview.watch.step, ...preview.plan,
        // A watch is pinned to its accepted revision. Only Rebind step can replace it.
        reviewed: false,
        conflict: (busy) => <p role="alert">{busy ? assigned : rebind}</p>,
        onCreated: ({ taskId, state }) => toast(state === "failed" ? "Crew task could not start." :
          state === "running" ? "Crew started." : "Task assigned to Crew.", state === "failed" ? "failed" : "done",
          { label: "Open on the board", run: () => navigate({ name: "crew", tab: "activity", task: taskId, repo: project.id }) }),
      } : undefined} />}
  </article>;
}
