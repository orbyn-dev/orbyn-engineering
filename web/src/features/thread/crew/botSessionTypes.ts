import type { Approval } from "../../../api/types";
import type { BotSessionState } from "../../../generated/BotSessionState";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { FlowSubagentRow } from "../../../generated/FlowSubagentRow";
import type { FlowSubagents } from "../../../generated/FlowSubagents";

export interface BotToolCallItem {
  id: string;
  kind: "read" | "edit" | "run";
  label: string;
  running?: boolean;
}

/**
 * Structural alias of `DelegatedBotSummary` including the live delegation bridge fields
 * (`worker_thread_id`, `worktree`, `owned_paths`, `context_percent`,
 * `active_tool_calls`, `last_error`, `last_summary`).
 */
export type DelegatedBotSummaryExt = DelegatedBotSummary;

export interface BotSessionPanelProps {
  bot: DelegatedBotSummaryExt;
  threadId?: string;
  projectId: string;
  worktree?: string | null;
  ownedPaths?: readonly string[];
  contextPercent?: number | null;
  subagents?: FlowSubagents | null;
  helpers?: readonly FlowSubagentRow[];
  toolCalls?: readonly BotToolCallItem[];
  onStop?: (botId: string) => void;
  /** Refresh the thread's bot summaries after a direct message acknowledgment. */
  onRefreshBots?: () => void;
  onViewDiff?: () => void;
  /** True only when the goal is explicitly active; gates goal-stays-Active copy in to-do run state. */
  goalActive?: boolean;
}

export type BotTranscriptEntry =
  | {
      kind: "message";
      id: string;
      role: "user" | "assistant";
      text: string;
      done: boolean;
      optimistic?: boolean;
    }
  | {
      kind: "reasoning";
      id: string;
      text: string;
      done: boolean;
    }
  | {
      kind: "tool";
      id: string;
      toolKind: "read" | "edit" | "run";
      label: string;
      running: boolean;
    }
  | {
      kind: "approval";
      id: string;
      approval: Approval;
    }
  | {
      kind: "summary";
      id: string;
      text: string;
    }
  | {
      kind: "error";
      id: string;
      text: string;
    };

/** Whether a bot session is actively executing/working and can be stopped. */
export function isBotActiveState(state: BotSessionState): boolean {
  return state === "acquiring" || state === "executing" || state === "compacting";
}
