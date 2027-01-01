import { Check, ChevronRight, GitBranch } from "lucide-react";
import { useMemo, type ReactNode } from "react";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { DiffSummaryItem } from "../../../product/timeline/types";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { useConnectionKind } from "../../../product/state/connection";
import { routeHref } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { botTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import {
  BotFace,
  DEFAULT_BOT_FACE_STYLE,
  formatCrewModelLabel,
  isBotFailed,
  isBotWaitingApproval,
  useCrewProfiles,
  type CrewRoleConfig,
} from "../../crew";
import { useCachedThreadIssues } from "../../issues";
import { repoKey, useThreadPullEntry, useThreadPulls } from "../../pulls";
import { botFaceRoleOf, botFaceStateOf } from "../crew/botMapping";
import { SessionCheckpoint } from "./SessionCheckpoint";
import "./sessionFollow.css";

type BotPillTone = "work" | "done" | "wait" | "fail" | "idle";

function botStatusPill(bot: DelegatedBotSummary): { tone: BotPillTone; label: string } {
  const custom = bot.status_label?.trim();
  if (isBotFailed(bot)) return { tone: "fail", label: custom || "Failed" };
  if (isBotWaitingApproval(bot) || bot.state === "paused") return { tone: "wait", label: custom || "Waiting" };
  if (bot.state === "retired") return { tone: "done", label: custom || "Done" };
  if (bot.state === "executing" || bot.state === "acquiring" || bot.state === "compacting") {
    return { tone: "work", label: custom || "Working" };
  }
  if (bot.state === "queued") return { tone: "wait", label: custom || "Waiting" };
  if (bot.last_summary?.trim()) return { tone: "done", label: custom || "Done" };
  return { tone: "idle", label: custom || "Idle" };
}

function botModelSublabel(bot: DelegatedBotSummary, roles: readonly CrewRoleConfig[]): string {
  const match = roles.find(
    (role) => role.id === bot.bot_id || role.name.trim().toLowerCase() === bot.bot_name.trim().toLowerCase(),
  );
  if (!match) return "";
  const provider = match.provider?.trim();
  const model = match.model?.trim() ? formatCrewModelLabel(match.model) : "";
  return [provider, model].filter(Boolean).join(" · ");
}

function Disclosure({
  title,
  count,
  meta,
  defaultOpen,
  children,
}: {
  title: string;
  count: number;
  meta?: string;
  defaultOpen?: boolean;
  children: ReactNode;
}) {
  if (!count) return null;
  return (
    <details className="sp-disc" open={defaultOpen}>
      <summary className="sp-disc-hd">
        <ChevronRight size={14} className="sp-disc-chev" aria-hidden="true" />
        <span>{title}</span>
        <span className="sp-cnt">{count}</span>
        {meta ? <span className="sp-disc-meta">{meta}</span> : null}
      </summary>
      <div className="sp-disc-body">{children}</div>
    </details>
  );
}

/** A projection of the open thread. This surface never starts a background read. */
export function SessionSummary({
  threadId,
  bots,
  onClose,
  onSelectBot,
  showHeader = true,
  showCheckpoint = true,
}: {
  threadId: string;
  bots?: readonly DelegatedBotSummary[];
  onClose(): void;
  onSelectBot?(botId: string): void;
  showHeader?: boolean;
  showCheckpoint?: boolean;
}) {
  const thread = useWorkspace((state) => state.threads[threadId]);
  const items = useThreadLogs((state) => state.logs[threadId]?.items);
  const background = useThreadLogs((state) => state.logs[threadId]?.backgroundTasks);
  const connection = useConnectionKind();
  const openPanelTab = useUi((state) => state.openPanelTab);
  const projectProfile = useCrewProfiles((state) => (thread?.project_id ? state.projects[thread.project_id] : undefined));
  const globalRoles = useCrewProfiles((state) => state.global.roles);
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

  const roles = projectProfile && !projectProfile.useGlobalDefaults ? projectProfile.roles : globalRoles;
  const state = thread.active_run?.state ?? thread.last_run_state;
  const failedRepos = new Set(pulls.failedRepos.map(repoKey));
  const partial = pulls.failed || failedRepos.size > 0;
  const rows = pulls.failed && !failedRepos.size ? [] : (pulls.rows ?? []).filter(({ repo }) => !failedRepos.has(repoKey(repo)));
  const threadBots = (bots ?? []).filter((bot) => bot.thread_id === threadId);
  const workingBots = threadBots.filter((bot) => botStatusPill(bot).tone === "work").length;

  const linkedEntries = [
    ...issues.items.map((issue) => (
      <li key={JSON.stringify([issue.tracker, issue.scope, issue.key])}>
        <a onClick={onClose} href={routeHref({ name: "issues", tracker: issue.tracker, scope: issue.scope, key: issue.key })}>
          {issue.display_key} · {issue.title}
        </a>
      </li>
    )),
    ...rows.map(({ repo, pull }) => {
      const detailRepoId = "detailRepoId" in repo ? repo.detailRepoId : repo.id;
      return (
        <li key={`${repo.id ?? ""}:${pull.number}`}>
          <a onClick={onClose} href={routeHref({ name: "pulls", project: thread.project_id, number: Number(pull.number), ...(detailRepoId === undefined ? {} : { repo: detailRepoId }) })}>
            {repo.name} #{String(pull.number)} · {pull.title}
          </a>
        </li>
      );
    }),
  ];
  const linkedMeta = linkedEntries.length === 1
    ? (issues.items[0]?.display_key ?? (rows[0] ? `PR #${String(rows[0].pull.number)}` : undefined))
    : undefined;

  const totalAdd = files.reduce((sum, file) => sum + (file.additions ?? 0), 0);
  const totalDel = files.reduce((sum, file) => sum + (file.deletions ?? 0), 0);
  const changesMeta = files.some((file) => file.additions !== null || file.deletions !== null)
    ? `+${totalAdd} -${totalDel}`
    : undefined;

  const bgTasks = Object.values(background ?? {});
  const bgMeta = bgTasks.length === 1 ? (bgTasks[0]!.tool || bgTasks[0]!.kind) : undefined;

  const handleBotClick = (botId: string) => {
    if (onSelectBot) onSelectBot(botId);
    else openPanelTab(botTabId(botId));
    onClose();
  };

  return (
    <section aria-label="Session details" className="sp-summary-stack">
      {showHeader && (
        <div className="sp-summary-head">
          <strong>{thread.title}</strong>
          <div className="sp-summary-meta">
            {(thread.engine || thread.model) && (
              <span className="sp-badge">{[thread.engine, thread.model].filter(Boolean).join(" · ")}</span>
            )}
            {thread.worktree?.branch && (
              <span className="sp-badge">
                <GitBranch size={12} aria-hidden="true" />
                <span className="sp-mono">{thread.worktree.branch}</span>
              </span>
            )}
            {state && <span className="sp-badge">{runStateLabels[state]}</span>}
            {connection && <span className="sp-badge">Last known status</span>}
          </div>
        </div>
      )}
      {thread.goal && (
        <p className="sp-summary-goal">
          Goal · {thread.goal.objective} · {thread.goal.status.replaceAll("_", " ")}
        </p>
      )}
      <Disclosure
        title="Bots"
        count={threadBots.length}
        meta={workingBots > 0 ? `${workingBots} working` : "Select a row to open its tab"}
        defaultOpen
      >
        <ul className="sp-bot-list">
          {threadBots.map((bot) => {
            const pill = botStatusPill(bot);
            const sublabel = botModelSublabel(bot, roles);
            return (
              <li key={bot.bot_id}>
                <button
                  type="button"
                  className="sp-bot-row"
                  aria-label={`Open ${bot.bot_name} tab · ${pill.label}`}
                  onClick={() => handleBotClick(bot.bot_id)}
                >
                  <BotFace
                    role={botFaceRoleOf(bot.role, bot.bot_id)}
                    faceStyle={bot.face_style ?? DEFAULT_BOT_FACE_STYLE}
                    state={botFaceStateOf(bot)}
                    size={24}
                    halo={false}
                    animated={false}
                    phaseSeed={bot.bot_id}
                    className="sp-bot-face"
                  />
                  <span className="sp-bot-info">
                    <span className="sp-bot-name" title={bot.bot_name}>{bot.bot_name}</span>
                    {sublabel ? <span className="sp-bot-sub">{sublabel}</span> : null}
                  </span>
                  <span className={`sp-pill sp-pill-${pill.tone}`}>
                    {pill.tone === "done" ? <Check size={11} aria-hidden="true" /> : <span className="sp-dot" aria-hidden="true" />}
                    {pill.label}
                  </span>
                  <ChevronRight size={14} className="sp-bot-jump" aria-hidden="true" />
                </button>
              </li>
            );
          })}
        </ul>
      </Disclosure>
      <Disclosure title="Linked work" count={linkedEntries.length} meta={linkedMeta}>
        <ul className="sp-disc-list">{linkedEntries}</ul>
      </Disclosure>
      {issues.failed && (
        <div className="sp-line" role="alert">
          Couldn’t read linked issues
          <Button small onClick={() => void issues.retry()}>Retry issues</Button>
        </div>
      )}
      {partial && (
        <div className="sp-line" role="alert">
          {rows.length ? "Some linked pull requests are unavailable" : "Couldn’t read linked pull requests"}
          <Button
            small
            disabled={pulls.busy}
            onClick={() => {
              const store = useThreadPulls.getState();
              if (failedRepos.size) void store.retryFailed(threadId);
              else void store.refresh(thread);
            }}
          >
            Retry pull requests
          </Button>
        </div>
      )}
      <Disclosure title="Latest changes" count={files.length} meta={changesMeta}>
        <ul className="sp-disc-list">
          {files.map(({ path, additions, deletions }) => (
            <li key={path}>
              {path}
              {additions !== null && ` +${additions}`}
              {deletions !== null && ` −${deletions}`}
            </li>
          ))}
        </ul>
      </Disclosure>
      <Disclosure title="Attached sources" count={sources.size}>
        <ul className="sp-disc-list">
          {Array.from(sources, ([id, name]) => <li key={id}>{name}</li>)}
        </ul>
      </Disclosure>
      <Disclosure title="Background tasks" count={bgTasks.length} meta={bgMeta}>
        <ul className="sp-disc-list">
          {bgTasks.map((task) => <li key={task.taskId}>{task.tool || task.kind} · {task.state}</li>)}
        </ul>
      </Disclosure>
      {showCheckpoint && <SessionCheckpoint threadId={threadId} />}
    </section>
  );
}
