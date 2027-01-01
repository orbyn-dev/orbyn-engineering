import type { LocalServer } from "../../../api/types";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { checksSummary, checksTone, numberLabel, stateWord } from "../../../product/pulls/labels";
import { backgroundTaskTitle, formatHeartbeatDuration } from "../../../product/timeline/backgroundTasks";
import type { BackgroundTaskKind, BackgroundTaskState, SubagentActivity } from "../../../product/timeline/types";
import { repoKey, type PullRow } from "../../pulls";
import { botStatusLabelOf, isDelegatedBotLive } from "../crew/botMapping";

export type BackgroundWorkGroupKind = "subagents" | "commands" | "pulls";

export type BackgroundWorkTone = "running" | "warn" | "pass" | "fail" | "neutral";

export type BackgroundWorkTarget =
  | { kind: "bot"; botId: string }
  | { kind: "subagent"; subagentId: string; agentThreadId: string | null; parentToolCallId: string | null }
  | { kind: "background_task"; taskId: string; toolCallId: string | null; taskKind: BackgroundTaskKind }
  | { kind: "server"; port: number; url: string }
  | { kind: "pull"; number: number; repoId?: string };

export interface BackgroundWorkItem {
  id: string;
  group: BackgroundWorkGroupKind;
  title: string;
  subtitle: string | null;
  statusLabel: string;
  tone: BackgroundWorkTone;
  target: BackgroundWorkTarget;
}

export interface BackgroundWorkGroup {
  kind: BackgroundWorkGroupKind;
  label: string;
  count: number;
  items: readonly BackgroundWorkItem[];
}

export interface BackgroundWorkSummary {
  totalCount: number;
  summaryText: string;
  groups: readonly BackgroundWorkGroup[];
}

export interface BackgroundWorkInput {
  bots?: readonly DelegatedBotSummary[];
  subagents?: readonly SubagentActivity[];
  /** When false, unsettled `log.subagents` entries are ignored so ended/cancelled runs leave no phantom rows. */
  hasActiveRun?: boolean;
  backgroundTasks?: Readonly<Record<string, BackgroundTaskState>>;
  servers?: readonly LocalServer[];
  pullRows?: readonly PullRow[] | null;
  watchedByRepo?: Readonly<Record<string, readonly number[]>>;
}

const TERMINAL_SUBAGENT_STATUS = /^(completed|done|finished|success|failed|errored|error|cancel)/i;

const ROLE_LABELS: Readonly<Record<CrewBotRole, string>> = {
  architect: "Architect",
  builder: "Builder",
  reviewer: "Reviewer",
  researcher: "Researcher",
  tester: "Tester",
  designer: "Designer",
  custom: "Custom",
};

function formatSubagentName(agent: SubagentActivity): string {
  return agent.agentPath?.split(/[/\\]/).filter(Boolean).pop() ?? agent.tool ?? "Subagent";
}

function formatSubagentStatus(status: string | null): string {
  if (!status || status.trim() === "") return "Running";
  const words = status
    .trim()
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/[_-]+/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1).toLowerCase();
}

function isSubagentActive(agent: SubagentActivity): boolean {
  const status = agent.status?.trim() ?? "";
  return status === "" || !TERMINAL_SUBAGENT_STATUS.test(status);
}

function formatTaskRunningLabel(task: BackgroundTaskState): string {
  return task.elapsedSecs !== undefined ? `Running · ${formatHeartbeatDuration(task.elapsedSecs)}` : "Running";
}

function mapPullTone(tone: ReturnType<typeof checksTone>): BackgroundWorkTone {
  if (tone === "fail") return "fail";
  if (tone === "running") return "running";
  if (tone === "pass") return "pass";
  return "neutral";
}

function formatPullStatus(pull: PullRow["pull"]): { label: string; tone: BackgroundWorkTone } {
  const summary = checksSummary(pull);
  if (summary) {
    return { label: summary.text, tone: mapPullTone(summary.tone) };
  }
  const tone = checksTone(pull);
  if (tone === "fail") return { label: "Checks failing", tone: "fail" };
  if (tone === "running") return { label: "Checks running", tone: "running" };
  if (tone === "pass") return { label: "Checks passing", tone: "pass" };
  return { label: "No checks", tone: "neutral" };
}

function plural(count: number, singular: string, pluralWord: string): string {
  return `${count} ${count === 1 ? singular : pluralWord}`;
}

/**
 * Pure projection of active background work for the current thread into 3 groups:
 * Subagents / Workers, Background commands, and Watched pull requests.
 * Returns `null` when there is zero active background work so quiet threads render nothing.
 */
export function buildBackgroundWorkSummary(input: BackgroundWorkInput): BackgroundWorkSummary | null {
  const tasks = Object.values(input.backgroundTasks ?? {}).filter((task) => task.state === "running");

  const subagentItems: BackgroundWorkItem[] = [];
  for (const bot of input.bots ?? []) {
    if (!isDelegatedBotLive(bot)) continue;
    subagentItems.push({
      id: `bot:${bot.bot_id}`,
      group: "subagents",
      title: bot.bot_name,
      subtitle: ROLE_LABELS[bot.role] ?? bot.role,
      statusLabel: botStatusLabelOf(bot),
      tone: bot.state === "paused" ? "warn" : "running",
      target: { kind: "bot", botId: bot.bot_id },
    });
  }

  const agentTasks = tasks.filter((task) => task.kind === "agent");
  const consumedAgentTaskIds = new Set<string>();
  const representedSubagentIds = new Set<string>();

  if (input.hasActiveRun !== false) {
    for (const agent of input.subagents ?? []) {
      if (!isSubagentActive(agent)) continue;
      representedSubagentIds.add(agent.id);
      if (agent.parentToolCallId) representedSubagentIds.add(agent.parentToolCallId);

      const matchedTask = agentTasks.find(
        (task) =>
          task.taskId === agent.id ||
          (task.toolCallId != null &&
            (task.toolCallId === agent.parentToolCallId || task.toolCallId === agent.id)),
      );
      if (matchedTask) consumedAgentTaskIds.add(matchedTask.taskId);

      const meta = [agent.model, agent.effort].filter(Boolean).join(" · ");
      const baseStatus = formatSubagentStatus(agent.status);
      const statusLabel =
        matchedTask?.elapsedSecs !== undefined
          ? `${baseStatus} · ${formatHeartbeatDuration(matchedTask.elapsedSecs)}`
          : baseStatus;

      subagentItems.push({
        id: `subagent:${agent.id}`,
        group: "subagents",
        title: formatSubagentName(agent),
        subtitle: meta || null,
        statusLabel,
        tone: "running",
        target: {
          kind: "subagent",
          subagentId: agent.id,
          agentThreadId: agent.agentThreadId ?? null,
          parentToolCallId: agent.parentToolCallId ?? null,
        },
      });
    }
  }

  for (const task of agentTasks) {
    if (consumedAgentTaskIds.has(task.taskId)) continue;
    if (representedSubagentIds.has(task.taskId)) continue;
    if (task.toolCallId && representedSubagentIds.has(task.toolCallId)) continue;
    subagentItems.push({
      id: `task:${task.taskId}`,
      group: "subagents",
      title: backgroundTaskTitle(task),
      subtitle: "Agent",
      statusLabel: formatTaskRunningLabel(task),
      tone: "running",
      target: {
        kind: "background_task",
        taskId: task.taskId,
        toolCallId: task.toolCallId ?? null,
        taskKind: task.kind,
      },
    });
  }

  const commandItems: BackgroundWorkItem[] = [];
  for (const task of tasks) {
    if (task.kind === "agent") continue;
    commandItems.push({
      id: `task:${task.taskId}`,
      group: "commands",
      title: backgroundTaskTitle(task),
      subtitle: task.cwd ?? (task.kind === "workflow" ? "Workflow" : "Shell"),
      statusLabel: formatTaskRunningLabel(task),
      tone: "running",
      target: {
        kind: "background_task",
        taskId: task.taskId,
        toolCallId: task.toolCallId ?? null,
        taskKind: task.kind,
      },
    });
  }

  for (const server of input.servers ?? []) {
    const address = `localhost:${server.port}`;
    commandItems.push({
      id: `server:${server.port}:${server.pid}`,
      group: "commands",
      title: address,
      subtitle: server.process.trim() || "Dev server",
      statusLabel: "Listening",
      tone: "pass",
      target: {
        kind: "server",
        port: server.port,
        url: `http://${address}`,
      },
    });
  }

  const watchedByRepo = input.watchedByRepo ?? {};
  const pullEntries = (input.pullRows ?? [])
    .map((row) => {
      const watched = (watchedByRepo[repoKey(row.repo)] ?? []).includes(row.pull.number);
      return { row, watched };
    })
    .filter(({ row, watched }) => watched || row.pull.state === "open")
    .sort((a, b) => {
      if (a.watched !== b.watched) return a.watched ? -1 : 1;
      return a.row.pull.number - b.row.pull.number;
    });

  const pullItems: BackgroundWorkItem[] = pullEntries.map(({ row, watched }) => {
    const { pull, repo } = row;
    const prefix = repo.name ? `${repo.name} ` : "";
    const status = formatPullStatus(pull);
    const stateLabel = pull.draft ? "Draft" : stateWord(pull);
    const subtitleParts = [watched ? "Watching" : null, stateLabel, pull.head].filter(
      (part): part is string => Boolean(part),
    );
    return {
      id: `pull:${repoKey(repo)}:${pull.number}`,
      group: "pulls",
      title: `${prefix}${numberLabel(pull)} ${pull.title}`,
      subtitle: subtitleParts.length > 0 ? subtitleParts.join(" · ") : null,
      statusLabel: status.label,
      tone: status.tone,
      target: {
        kind: "pull",
        number: pull.number,
        ...((() => {
          const detailRepoId = "detailRepoId" in repo ? repo.detailRepoId : (repo.primary ? undefined : repo.id);
          return detailRepoId === undefined ? {} : { repoId: detailRepoId };
        })()),
      },
    };
  });

  const groups: BackgroundWorkGroup[] = [];
  const summaryParts: string[] = [];

  if (subagentItems.length > 0) {
    groups.push({ kind: "subagents", label: "Subagents", count: subagentItems.length, items: subagentItems });
    summaryParts.push(plural(subagentItems.length, "subagent", "subagents"));
  }
  if (commandItems.length > 0) {
    groups.push({ kind: "commands", label: "Background commands", count: commandItems.length, items: commandItems });
    summaryParts.push(plural(commandItems.length, "command", "commands"));
  }
  if (pullItems.length > 0) {
    groups.push({ kind: "pulls", label: "Watched pull requests", count: pullItems.length, items: pullItems });
    summaryParts.push(plural(pullItems.length, "PR", "PRs"));
  }

  if (groups.length === 0) return null;

  return {
    totalCount: subagentItems.length + commandItems.length + pullItems.length,
    summaryText: summaryParts.join(" · "),
    groups,
  };
}
