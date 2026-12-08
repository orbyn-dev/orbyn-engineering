import type { Approval } from "../../../api/types";
import type { BotSessionState } from "../../../generated/BotSessionState";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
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
 * Structural extension of `DelegatedBotSummary` reading additive backend fields
 * (`worker_thread_id`, `worktree`, `owned_paths`, `context_percent`,
 * `active_tool_calls`, `last_error`, `last_summary`) without mutating generated types.
 */
export interface DelegatedBotSummaryExt extends DelegatedBotSummary {
  worker_thread_id?: string | null;
  worktree?: string | null;
  owned_paths?: readonly string[];
  context_percent?: number | null;
  active_tool_calls?: readonly BotToolCallItem[];
  last_error?: string | null;
  last_summary?: string | null;
}

/** Additive direct-bot channel post payload with deterministic `target_bot_id` steering. */
export interface DirectBotPostRequest extends ThreadPostRequest {
  target_bot_id?: string | null;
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
