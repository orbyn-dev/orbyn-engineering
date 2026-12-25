import { useEffect, useMemo, useState, type ComponentType } from "react";
import "../../../styles/pages.css";
import { ArrowUpRight, ChevronRight } from "lucide-react";
import type { Project, Thread } from "../../../api/types";
import { relativeTime } from "../../../lib/format";
import { useAsync } from "../../../lib/useAsync";
import { useSidebarDrawer } from "../../../product/shell/sidebarDrawer";
import { useConnectionKind } from "../../../product/state/connection";
import { navigate, type Route } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { NativeButton } from "../../../ui/native";
import { Dialog } from "../../../ui/Dialog";
import { useSharedNeeds } from "../../crew";
import { useProjectIssueLinks } from "../../issues";
import { api, projectSessionPlans, pullsApi } from "../api";
import { closeProjectOverview, useOverviewProject } from "./overviewState";
import "./projectOverview.css";

type PlanReader = ComponentType<{ threadId: string; onClose(): void; onNavigate?(): void }>;
interface OverviewRow {
  key: string;
  title: string;
  note: string;
  open(): void;
}

function Group({ title, rows }: { title: string; rows: OverviewRow[] }) {
  const [expanded, setExpanded] = useState(false);
  if (!rows.length) return null;
  return <section aria-label={title} className="po-group">
    <div className="po-line">
      <h3>{title} <span>{rows.length}</span></h3>
      {rows.length > 3 && <NativeButton size="sm" variant="ghost" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
        {expanded ? "Show fewer" : `See all ${rows.length}`}
      </NativeButton>}
    </div>
    <div className="po-items">
      {(expanded ? rows : rows.slice(0, 3)).map((row) =>
        <button type="button" key={row.key} onClick={row.open}>
          <span>{row.title}<small>{row.note}</small></span><ChevronRight aria-hidden size={15} />
        </button>)}
    </div>
  </section>;
}

function Unavailable({ label, retry }: { label: string; retry(): void }) {
  return <div className="po-line" role="alert">{label}<NativeButton size="sm" onClick={retry}>Retry</NativeButton></div>;
}

function go(route: Route) {
  closeProjectOverview();
  useSidebarDrawer.getState().close();
  navigate(route);
}

export function ProjectOverviewHost({ PlanDialog }: { PlanDialog: PlanReader }) {
  const id = useOverviewProject();
  return id ? <SelectedProject key={id} id={id} PlanDialog={PlanDialog} /> : null;
}

function SelectedProject({ id, PlanDialog }: { id: string; PlanDialog: PlanReader }) {
  const project = useVisibleProjects()?.find((item) => item.id === id);
  const failed = useWorkspace((state) => state.projects.error);
  if (!project || !project.trusted || failed) return <Dialog title="Project overview" onClose={closeProjectOverview}>
    {failed ? <Unavailable label="Couldn’t read projects" retry={useWorkspace.getState().refreshProjects} />
      : !project ? <p>This project is no longer available.</p>
      : <NativeButton onClick={() => go({ name: "trust", projectId: id, threadId: null })}>Review trust for {project.name}</NativeButton>}
  </Dialog>;
  return <Overview project={project} PlanDialog={PlanDialog} />;
}

const openThread = (thread: Thread) => () => go({ name: "thread", id: thread.id });
const threadRow = (thread: Thread, note: string): OverviewRow => ({
  key: thread.id, title: thread.title || "Untitled thread", note, open: openThread(thread),
});

/** One selected project. Never request a plan, run, issue or check for every row. */
function Overview({ project, PlanDialog }: { project: Project; PlanDialog: PlanReader }) {
  const id = project.id;
  const [selected, setSelected] = useState<string | null>(null);
  const catalog = useWorkspace((state) => state.threadIds[id]);
  const byId = useWorkspace((state) => state.threads);
  const approvals = useWorkspace((state) => state.approvals);
  const refreshThreads = () => void useWorkspace.getState().refreshThreads(id);
  const connection = useConnectionKind();
  const needs = useSharedNeeds()?.state;
  useEffect(() => {
    if (!useWorkspace.getState().threadIds[id]) void useWorkspace.getState().refreshThreads(id);
  }, [id]);
  const threads = useMemo(() => (catalog?.data ?? []).flatMap((key) => {
    const thread = byId[key];
    return thread && thread.project_id === id && !thread.scratch && !thread.project_removed && !thread.lifecycle?.archived_at ? [thread] : [];
  }).sort((a, b) => b.updated_at.localeCompare(a.updated_at)), [catalog, byId, id]);
  const ids = useMemo(() => new Set(threads.map((thread) => thread.id)), [threads]);
  const issues = useProjectIssueLinks(ids);
  const plans = useAsync(`project-plans:${id}`, (signal) => projectSessionPlans(id, signal));
  const tasks = useAsync(`project-jobs:${id}`, (signal) => api.tasks(signal));
  const pulls = useAsync(`project-open-pulls:${id}`, (signal, how) =>
    pullsApi.projectPulls(id, "", signal, undefined, "open", how.force), { enabled: project.is_git });
  const latest = threads.find((thread) => !thread.lifecycle?.parent_thread_id);
  const stale = Boolean(connection || catalog?.error);
  const waiting = new Set((approvals.error ? [] : approvals.data ?? []).filter((a) => a.state === "pending").map((a) => a.thread_id));
  const decisions: OverviewRow[] = [];
  const running: OverviewRow[] = [];
  const goals: OverviewRow[] = [];
  for (const thread of threads) {
    const run = thread.active_run;
    const goal = thread.goal;
    if (waiting.has(thread.id) || run?.state === "awaiting_approval") decisions.push(threadRow(thread, "Approval requested"));
    else if (thread.lifecycle?.limit) decisions.push(threadRow(thread, "Usage limit reached"));
    else if (goal?.status === "blocked") decisions.push(threadRow(thread, "Goal blocked"));
    if (run && ["starting", "admitted", "running"].includes(run.state)) running.push(threadRow(thread, `${run.state} · ${relativeTime(thread.updated_at)}`));
    if (goal && goal.status !== "complete") goals.push({ ...threadRow(thread, `${thread.title} · ${goal.status.replaceAll("_", " ")}`), title: goal.objective });
  }
  if (needs?.status === "ready") {
    for (const item of needs.items) {
      if (item.project && item.project !== id) continue;
      if (!item.thread || !ids.has(item.thread) || item.kind === "approval" || decisions.some((row) => row.key === item.thread)) continue;
      decisions.push(threadRow(byId[item.thread]!, "Crew request"));
    }
  }
  const planRows = (plans.data ?? []).filter((plan) => ids.has(plan.thread_id)).map((plan) => ({
    key: plan.plan_id, title: plan.title, open: () => setSelected(plan.thread_id),
    note: `Revision ${plan.revision}` + (plan.total_steps ? ` · ${plan.completed_steps} of ${plan.total_steps} complete` : ""),
  }));
  const openPulls = (pulls.data ?? []).filter((pull) => pull.state === "open");
  const pullRows: OverviewRow[] = openPulls.map((pull) => ({
    key: String(pull.number), title: `#${pull.number} · ${pull.title}`,
    note: [pull.head, pull.draft ? "Draft" : "", pull.review_state && pull.review_state !== "none" ? pull.review_state.replaceAll("_", " ") : ""].filter(Boolean).join(" · "),
    open: () => go({ name: "pulls", project: id, number: Number(pull.number) }),
  }));
  const review = pullRows.filter((_, i) => !openPulls[i]!.draft && openPulls[i]!.review_state === "review_required");
  const jobs = (tasks.data ?? []).filter((job) => job.project_id === id).map((job) => ({
    key: job.id, title: job.name, open: () => go({ name: "tasks", task: job.id }),
    note: !job.enabled ? "Paused" : job.next_run_at ? `Next run · ${new Date(job.next_run_at).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}` : job.schedule.kind.replaceAll("_", " "),
  }));
  const linked = issues.items.map((issue) => ({
    key: JSON.stringify([issue.tracker, issue.scope, issue.key]), title: `${issue.display_key} · ${issue.title}`,
    note: `${issue.tracker} · ${issue.scope} · ${issue.state.name}`,
    open: () => go({ name: "issues", tracker: issue.tracker, scope: issue.scope, key: issue.key }),
  }));
  const failures: { label: string; retry(): void }[] = [];
  if (catalog?.error) failures.push({ label: "sessions", retry: refreshThreads });
  if (approvals.error) failures.push({ label: "approvals", retry: useWorkspace.getState().refreshApprovals });
  if (needs?.status === "error" || (needs?.status === "ready" && needs.partial.length > 0)) failures.push({ label: "Crew requests", retry: needs.retry });
  if (plans.status === "error") failures.push({ label: "session plans", retry: plans.reload });
  if (pulls.status === "error") failures.push({ label: "pull requests", retry: pulls.reloadNow });
  if (issues.failed) failures.push({ label: "linked issues", retry: issues.retry });
  if (tasks.status === "error") failures.push({ label: "scheduled jobs", retry: tasks.reload });
  const failureLabel = failures.length > 0 ? `Couldn’t read ${failures.map((item) => item.label).join(", ")}` : null;
  const retryAll = () => { for (const item of failures) item.retry(); };
  return <Dialog title={`Project overview · ${project.name}`} onClose={closeProjectOverview} className="project-overview">
    <div className="po-line">
      {latest && <NativeButton size="sm" onClick={openThread(latest)}>Resume last session</NativeButton>}
      <NativeButton size="sm" variant="primary" icon={<ArrowUpRight size={14} aria-hidden />} onClick={() => go({ name: "new", projectId: id })}>New session</NativeButton>
    </div>
    {connection && <p role="status">{connection === "offline" ? "Offline" : "Disconnected"} · Showing last known activity</p>}
    {!catalog?.error && !catalog?.data && <p role="status">Reading sessions…</p>}
    {failureLabel && <Unavailable label={failureLabel} retry={retryAll} />}
    <Group title={stale ? "Last reported requests" : "Needs you"} rows={decisions} />
    <Group title="Review required" rows={review} />
    {plans.status !== "error" && <Group title="Attached plans" rows={planRows} />}
    <Group title="Goals" rows={goals} />
    {pulls.status !== "error" && <Group title="Open pull requests" rows={pullRows} />}
    {!issues.failed && <Group title="Linked issues" rows={linked} />}
    <Group title={stale ? "Last reported activity" : "Active runs"} rows={running} />
    {tasks.status !== "error" && <Group title="Scheduled jobs" rows={jobs} />}
    {selected && ids.has(selected) && <PlanDialog key={selected} threadId={selected} onNavigate={closeProjectOverview} onClose={() => { setSelected(null); plans.reload(); }} />}
  </Dialog>;
}
