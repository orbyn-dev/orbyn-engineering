import type { FlowRunPage } from "../../../../generated/FlowRunPage";
import { queueReturnKey, useRememberQueue } from "../../../../lib/useQueueReturn";
import { connectionKind, useConnection } from "../../../../product/state/connection";
import { navigationGuarded } from "../../../../product/state/navigationGuard";
import { navigate, parseRoute, routeHref, useRoute } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { runReceipt } from "../useRunVerify";

function sourcePull(run: FlowRunPage, route: ReturnType<typeof parseRoute>) {
  // Wide Reviews can show a verified pull before the URL names it. RunPage
  // checks the rendered project and number as well as this address.
  const project = run.follow_up?.project_id;
  const number = run.pull?.number;
  if (!project || !number || route.name !== "pulls" || route.repo || route.branch || route.tab ||
      (route.project !== undefined && (route.project !== project || route.number !== number))) return;
  return routeHref({ name: "pulls", project, number, run: true });
}

function editable(run: FlowRunPage, workspace: ReturnType<typeof useWorkspace.getState>) {
  const target = run.follow_up;
  if (!target || !run.finished || !target.thread_id.trim() || !target.project_id.trim()) return false;
  const thread = workspace.threads[target.thread_id];
  return thread?.id === target.thread_id && thread.project_id === target.project_id &&
    !workspace.missingThreads[target.thread_id] && !thread.scratch && !thread.project_removed &&
    !thread.lifecycle?.archived_at && !thread.lifecycle?.parent_thread_id &&
    !["subagent", "crew", "side"].includes(thread.lifecycle?.relation ?? "") &&
    !!workspace.projects.data?.some((project) => project.id === target.project_id && project.trusted);
}

function connected(state: ReturnType<typeof useConnection.getState>) {
  return !state.remote && !state.restarting && !connectionKind(state);
}

export function useFollowUpAvailable(run: FlowRunPage) {
  const online = useConnection(connected);
  const eligible = useWorkspace((state) => editable(run, state));
  const route = useRoute();
  return online && eligible && !!sourcePull(run, route);
}

function receipt(run: FlowRunPage) {
  return JSON.stringify([...runReceipt(run), run.follow_up?.project_id, run.follow_up?.thread_id]);
}

let origin: { key: string; receipt: string; finding: string; top: number; expanded: boolean } | undefined;

export function returningFinding(run: FlowRunPage) {
  if (origin && origin.key === queueReturnKey() && origin.receipt === receipt(run)) return origin.finding;
}

function reader(button: HTMLButtonElement) {
  return button.closest<HTMLElement>(".pulls-workspace-detail, main");
}

export function restoreFollowUp(run: FlowRunPage, finding: string, button: HTMLButtonElement | null) {
  const saved = origin;
  if (!button || !saved || returningFinding(run) !== finding) return;
  requestAnimationFrame(() => {
    if (!button.isConnected || origin !== saved || saved.key !== queueReturnKey()) return;
    origin = undefined;
    const check = button.closest("section")?.querySelector("details");
    if (check) check.open = saved.expanded;
    const pane = reader(button);
    if (pane) pane.scrollTop = saved.top;
    button.focus({ preventScroll: true });
    button.scrollIntoView?.({ block: "nearest" });
  });
}

export function useOpenFollowUp() {
  const remember = useRememberQueue();
  return (run: FlowRunPage, finding: string, reference: string, button: HTMLButtonElement): boolean => {
    const href = sourcePull(run, parseRoute(window.location.hash));
    const target = run.follow_up;
    if (!href || !target || !reference.trim() || !button.isConnected || navigationGuarded() ||
        !connected(useConnection.getState()) || !editable(run, useWorkspace.getState())) return false;
    origin = {
      key: remember(href), receipt: receipt(run), finding,
      top: reader(button)?.scrollTop ?? 0,
      expanded: !!button.closest("section")?.querySelector("details")?.open,
    };
    const id = target.thread_id;
    navigate({ name: "thread", id });
    const ui = useUi.getState();
    const draft = ui.drafts[id] ?? "";
    if (!draft.split("\n").includes(reference)) ui.setDraft(id, draft ? draft + "\n\n" + reference : reference);
    return true;
  };
}
