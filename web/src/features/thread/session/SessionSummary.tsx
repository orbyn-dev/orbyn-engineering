import { useMemo, type ReactNode } from "react";
import type { DiffSummaryItem } from "../../../product/timeline/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { useConnectionKind } from "../../../product/state/connection";
import { routeHref } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { useCachedThreadIssues } from "../../issues";
import { Button } from "../../../ui/controls";
import { repoKey, useThreadPullEntry, useThreadPulls } from "../../pulls";
import { SessionCheckpoint } from "./SessionCheckpoint";

function Group({ title, entries }: { title: string; entries: ReactNode[] }) {
  if (!entries.length) return null;
  return <details><summary>{title} · {entries.length}</summary><ul>{entries}</ul></details>;
}

/** A projection of the open thread. This surface never starts a background read. */
export function SessionSummary({ threadId, bots, onClose }: {
  threadId: string; bots?: readonly DelegatedBotSummary[]; onClose(): void;
}) {
  const thread = useWorkspace((state) => state.threads[threadId]);
  const items = useThreadLogs((state) => state.logs[threadId]?.items);
  const background = useThreadLogs((state) => state.logs[threadId]?.backgroundTasks);
  const connection = useConnectionKind();
  const issues = useCachedThreadIssues(threadId);
  const pulls = useThreadPullEntry(threadId);
  const { sources, files } = useMemo(() => {
    const sources = new Map<string, string>();
    let files: DiffSummaryItem["files"] = [];
    for (const item of items ?? []) {
      if (item.kind === "message") for (const file of item.attachments ?? []) sources.set(file.id, file.name);
      if (item.kind === "diff") files = item.files;
    }
    return { sources, files };
  }, [items]);
  if (!thread) return null;
  const state = thread.active_run?.state ?? thread.last_run_state;
  const failedRepos = new Set(pulls.failedRepos.map(repoKey));
  const partial = pulls.failed || failedRepos.size > 0;
  const rows = pulls.failed && !failedRepos.size ? [] : (pulls.rows ?? []).filter(({ repo }) => !failedRepos.has(repoKey(repo)));
  return <section aria-label="Session details" className="sp-summary">
    <strong>{thread.title}</strong>
    <div className="sp-note">{[thread.engine, thread.model, thread.worktree?.branch, state && runStateLabels[state], connection && "Last known status"].filter(Boolean).join(" · ")}</div>
    <SessionCheckpoint threadId={threadId} />
    {thread.goal && <p>Goal · {thread.goal.objective} · {thread.goal.status.replaceAll("_", " ")}</p>}
    <Group title="Linked work" entries={[
      ...issues.items.map((issue) => <li key={JSON.stringify([issue.tracker, issue.scope, issue.key])}><a onClick={onClose}
        href={routeHref({ name: "issues", tracker: issue.tracker, scope: issue.scope, key: issue.key })}>{issue.display_key} · {issue.title}</a></li>),
      ...rows.map(({ repo, pull }) => <li key={`${repo.id ?? ""}:${pull.number}`}><a onClick={onClose}
        href={routeHref({ name: "pulls", project: thread.project_id, number: Number(pull.number), repo: repo.id })}>{repo.name} #{String(pull.number)} · {pull.title}</a></li>),
    ]} />
    {issues.failed && <div className="sp-line" role="alert">Couldn’t read linked issues
      <Button small onClick={() => void issues.retry()}>Retry issues</Button></div>}
    {partial && <div className="sp-line" role="alert">
      {rows.length ? "Some linked pull requests are unavailable" : "Couldn’t read linked pull requests"}
      <Button small disabled={pulls.busy} onClick={() => {
        const store = useThreadPulls.getState();
        if (failedRepos.size) void store.retryFailed(threadId);
        else void store.refresh(thread);
      }}>Retry pull requests</Button>
    </div>}
    <Group title="Latest changes" entries={files.map(({ path, additions, deletions }) => <li key={path}>{path}
      {additions !== null && ` +${additions}`}{deletions !== null && ` −${deletions}`}</li>)} />
    <Group title="Bots" entries={(bots ?? []).filter((bot) => bot.thread_id === threadId).map((bot) =>
      <li key={bot.bot_id}>{bot.bot_name} · {bot.status_label || bot.state}</li>)} />
    <Group title="Attached sources" entries={Array.from(sources, ([id, name]) => <li key={id}>{name}</li>)} />
    <Group title="Background tasks" entries={Object.values(background ?? {}).map((task) =>
      <li key={task.taskId}>{task.tool || task.kind} · {task.state}</li>)} />
  </section>;
}
