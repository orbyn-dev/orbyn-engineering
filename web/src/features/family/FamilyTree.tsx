import { Bot, GitFork, MessageSquare } from "lucide-react";
import "../../styles/panelTabs.css";
import "../../styles/panelStrip.css";
import { useRef, type KeyboardEvent } from "react";
import type { Thread } from "../../api/types";
import type { CrewBotRole } from "../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../generated/DelegatedBotSummary";
import { useNow } from "../../lib/useNow";
import { navigate, parseRoute } from "../../product/state/route";
import { botTabId, useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { StatusPill, type StatusPillTone } from "../../ui/native";
import {
  resolveCrewSubagentBot,
  useBotSessionFocus,
  useCrewProfiles,
  type BotRole,
  type BotState,
} from "../crew";
import { relationLabel, rowStatus, type FamilyRow, type Relation, type RowStatus } from "./model";
import "./family.css";

const ICONS: Record<Relation, typeof GitFork> = { fork: GitFork, side: MessageSquare, subagent: Bot };

const STATUS_TONE: Record<RowStatus["kind"], StatusPillTone> = {
  running: "working",
  waiting: "waiting",
  failed: "failed",
  age: "idle",
};

const WIRE_ROLE_TO_FACE: Record<CrewBotRole, BotRole> = {
  builder: "builder",
  reviewer: "reviewer",
  designer: "designer",
  tester: "qa",
  researcher: "researcher",
  architect: "custom",
  custom: "custom",
};

function botStateFromThread(thread: Thread): BotState {
  if (thread.active_run) {
    if (thread.active_run.state === "awaiting_approval") return "waiting";
    if (thread.active_run.state === "admitted" || thread.active_run.state === "starting") return "thinking";
    return "working";
  }
  if (thread.last_run_state === "failed") return "failed";
  return "idle";
}

function crewTargetFor(
  thread: Thread,
  bots?: readonly DelegatedBotSummary[],
): { botId: string; botName: string; role: BotRole; parentThreadId: string; statusLabel: string } | null {
  const parentThreadId = thread.lifecycle?.parent_thread_id;
  if (thread.lifecycle?.relation !== "subagent" || !parentThreadId) return null;

  const matchedBot = bots?.find((entry) => entry.worker_thread_id === thread.id);
  if (matchedBot && matchedBot.bot_id.trim().toLowerCase() !== "chief") {
    return {
      botId: matchedBot.bot_id,
      botName: matchedBot.bot_name.trim() || matchedBot.bot_id,
      role: WIRE_ROLE_TO_FACE[matchedBot.role] ?? "custom",
      parentThreadId,
      statusLabel: matchedBot.status_label,
    };
  }

  const profiles = useCrewProfiles.getState();
  const roster = profiles.projects[thread.project_id]?.roles ?? profiles.global.roles;
  const resolved = resolveCrewSubagentBot(thread.title, roster);
  if (!resolved || resolved.isChief) return null;
  const statusLabel = thread.active_run
    ? thread.active_run.state === "awaiting_approval"
      ? "Waiting on approval"
      : "Working"
    : thread.last_run_state === "completed"
      ? "Done"
      : thread.last_run_state === "failed"
        ? "Failed"
        : thread.last_run_state === "cancelled" || thread.last_run_state === "interrupted"
          ? "Stopped"
          : "Idle";
  return {
    botId: resolved.botId,
    botName: resolved.botName,
    role: resolved.role,
    parentThreadId,
    statusLabel,
  };
}

/** The family as one tree, root first. A row opens its thread (or focuses the parent's native bot tab for Crew workers). */
export function FamilyTree({
  rows,
  bots,
  onOpen,
}: {
  rows: readonly FamilyRow[];
  bots?: readonly DelegatedBotSummary[];
  onOpen?(): void;
}) {
  const engines = useWorkspace((state) => state.engines.data);
  const now = useNow(true, 60_000);
  const rowRefs = useRef<Array<HTMLDivElement | null>>([]);
  const open = (thread: Thread) => {
    onOpen?.();
    const crewTarget = crewTargetFor(thread, bots);
    if (crewTarget) {
      useBotSessionFocus.getState().focus({
        id: crewTarget.botId,
        role: crewTarget.role,
        label: crewTarget.botName,
        threadId: crewTarget.parentThreadId,
        parentThreadId: crewTarget.parentThreadId,
        workerThreadId: thread.id,
        worktree: thread.worktree?.branch ?? null,
        statusLabel: crewTarget.statusLabel,
        state: botStateFromThread(thread),
      });
      const currentRoute = parseRoute(window.location.hash);
      if (currentRoute.name !== "thread" || currentRoute.id !== crewTarget.parentThreadId) {
        navigate({ name: "thread", id: crewTarget.parentThreadId });
      }
      useUi.getState().openPanelTab(botTabId(crewTarget.botId));
      return;
    }
    navigate({ name: "thread", id: thread.id });
  };
  const key = (event: KeyboardEvent, thread: Thread, index: number) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      rowRefs.current[(index + 1) % rows.length]?.focus();
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      rowRefs.current[(index - 1 + rows.length) % rows.length]?.focus();
      return;
    }
    if (event.key === "Home") {
      event.preventDefault();
      rowRefs.current[0]?.focus();
      return;
    }
    if (event.key === "End") {
      event.preventDefault();
      rowRefs.current[rows.length - 1]?.focus();
      return;
    }
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    open(thread);
  };
  return (
    <div className="fam-tree">
      {rows.map(({ thread, depth, relation, root, current }, index) => {
        const status = rowStatus(thread, now);
        const Icon = relation ? ICONS[relation] : null;
        return (
          <div
            key={thread.id}
            ref={(el) => {
              rowRefs.current[index] = el;
            }}
            className="fam-row"
            role="link"
            tabIndex={0}
            aria-current={current ? "true" : undefined}
            style={{ paddingInlineStart: 10 + depth * 18 }}
            onClick={() => open(thread)}
            onKeyDown={(event) => key(event, thread, index)}
          >
            <span className="fam-title">
              {root ? <span className="fam-pill">Root</span> : null}
              {Icon ? (
                <span className="fam-pill">
                  <Icon size={12} aria-hidden />
                  {relationLabel(relation)}
                </span>
              ) : null}
              <b>{thread.title}</b>
              {current ? <span className="fam-quiet">This thread</span> : null}
            </span>
            <StatusPill
              tone={STATUS_TONE[status.kind]}
              label={status.label}
              className="fam-status-pill"
            />
            <span className="fam-engine">{engines?.find((engine) => engine.id === thread.engine)?.name ?? thread.engine}</span>
          </div>
        );
      })}
    </div>
  );
}
