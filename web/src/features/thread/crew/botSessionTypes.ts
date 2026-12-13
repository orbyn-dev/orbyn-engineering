import type { Approval } from "../../../api/types";
import type { BotSessionState } from "../../../generated/BotSessionState";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { FlowSubagentRow } from "../../../generated/FlowSubagentRow";
import type { FlowSubagents } from "../../../generated/FlowSubagents";
import type { ThreadPostRequest } from "../../../generated/ThreadPostRequest";

export interface BotToolCallItem {
  id: string;
  kind: "read" | "edit" | "run";
  label: string;
  running?: boolean;
}

export interface BotSubWorkerItem {
  id: string;
  label: string;
  status: string;
  depth: 1;
}

/**
 * Structural alias of `DelegatedBotSummary` including the live delegation bridge fields
 * (`worker_thread_id`, `worktree`, `owned_paths`, `context_percent`,
 * `active_tool_calls`, `last_error`, `last_summary`).
 */
export type DelegatedBotSummaryExt = DelegatedBotSummary;

/** Additive direct-bot channel post payload with deterministic `target_bot_id` steering. */
export type DirectBotPostRequest = ThreadPostRequest;

export interface BotSessionPanelProps {
  bot: DelegatedBotSummaryExt;
  threadId?: string;
  projectId: string;
  worktree?: string | null;
  ownedPaths?: readonly string[];
  contextPercent?: number | null;
  subagents?: FlowSubagents | null;
  helpers?: readonly FlowSubagentRow[];
  subWorkers?: readonly BotSubWorkerItem[];
  toolCalls?: readonly BotToolCallItem[];
  onStop?: (botId: string) => void;
  onViewDiff?: () => void;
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
