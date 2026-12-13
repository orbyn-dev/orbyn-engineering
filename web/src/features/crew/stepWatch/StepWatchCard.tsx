import { useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { StepWatch } from "../../../generated/StepWatch";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { navigate, routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { StartCrewDialog } from "../brief/StartCrewDialog";
import { useCrewFlag } from "../flow/live/useCrewFlag";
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

/** Check the evidence both when opening the preview and when the person acts on it. */
async function verify(watch: StepWatch) {
  if (!watch.head || !/^[a-f0-9]{40,64}$/i.test(watch.head)) throw changed();
  const latest = await stepWatchApi.review(watch, { id: watch.id, head: watch.head });
  if (latest.id !== watch.id || latest.head !== watch.head || latest.project_id !== watch.project_id ||
    latest.repo_id !== watch.repo_id || latest.number !== watch.number || latest.thread_id !== watch.thread_id ||
    latest.step?.plan_id !== watch.step?.plan_id || latest.step?.revision !== watch.step?.revision ||
    latest.step?.step_id !== watch.step?.step_id || latest.step?.source_thread_id !== watch.step?.source_thread_id ||
    !latest.active || latest.status !== "failing" || latest.coverage !== "current") throw changed();
}

async function reviewPlan(watch: StepWatch) {
  await verify(watch);
  if (!watch.step) return null;
  const ref = watch.step;
  const state = await stepWatchApi.plan(watch.thread_id);
  if (ref.source_thread_id !== watch.thread_id || state.revision !== ref.revision || state.plan?.id !== ref.plan_id ||
    !state.plan.steps.some((step) => step.id === ref.step_id && !step.completed)) throw changed();
  return state.plan;
}

export function StepWatchCard({ watch, inThread = false }: { watch: StepWatch; inThread?: boolean }) {
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [preview, setPreview] = useState<{ watch: StepWatch; plan: SessionPlan | null } | null>(null);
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
  const run = async (action: "stop" | "review") => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      if (action === "stop") await stepWatchApi.stop(watch);
      else setPreview({ watch, plan: await reviewPlan(watch) });
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
      refreshStepWatches();
      refreshNeedsYou();
    }
  };
  return <article className="sw-box" aria-label={`Watched checks for PR #${watch.number}`} data-status={watch.status} data-coverage={watch.coverage}>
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
    {editing && watch.active ? <StepWatchSetup target={watch} close={() => setEditing(false)} /> :
      <div className="sw-actions">
        {watch.active && !remote && <>
          {canReview && <Button small tone="primary" disabled={busy} onClick={() => void run("review")}>Review fix with Crew</Button>}
          {watch.coverage === "stale" && <Button small disabled={busy} onClick={() => setEditing(true)}>Rebind step</Button>}
          <Button small tone="quiet" disabled={busy} onClick={() => void run("stop")}>Stop watching</Button>
        </>}
        {!inThread && <a href={routeHref({ name: "thread", id: watch.thread_id })}>Open session</a>}
      </div>}
    {preview && canReview && !remote && watch.active && preview.watch.id === watch.id && preview.watch.head === watch.head &&
      preview.watch.head && project && <StartCrewDialog project={project} onClose={() => setPreview(null)}
      review={{ number: preview.watch.number, head: preview.watch.head, verify: () => verify(preview.watch) }}
      handoff={preview.watch.step && preview.plan ? {
        reference: preview.watch.step, title: preview.watch.step_title ?? "Plan step", constraints: preview.plan.constraints,
        conflict: <p role="alert">The plan changed. Close this preview and rebind the step.</p>,
        onCreated: ({ taskId, state }) => toast(state === "failed" ? "Crew task could not start." :
          state === "running" ? "Crew started." : "Task assigned to Crew.", state === "failed" ? "failed" : "done",
          { label: "Open on the board", run: () => navigate({ name: "crew", tab: "activity", task: taskId, repo: project.id }) }),
      } : undefined} />}
  </article>;
}
