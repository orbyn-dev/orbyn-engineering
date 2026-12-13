import type { ThreadGateEvidence } from "../../../generated/ThreadGateEvidence";

/** Progress step inside a running review/task gate (`x-gate-running`). */
export type GateStepStatus = "done" | "running" | "pending";

export interface GateStep {
  id: string;
  label: string;
  status: GateStepStatus;
}

/** Severity of a finding or check issue in `x-gate-selected` / `t-gate`. */
export type GateFindingSeverity = "high" | "medium" | "low";

export interface GateDiffHunk {
  header?: string;
  removed?: { line: number; text: string };
  added?: { line: number; text: string };
}

/** One finding or check log entry inside `x-gate-selected` (`t-gate` / `t-gate-log`). */
export interface GateFinding {
  id: string;
  severity: GateFindingSeverity;
  title: string;
  location?: string;
  exitCode?: number | null;
  log?: string;
  hunk?: GateDiffHunk;
}

export interface GatePassedCheck {
  label: string;
  result: string;
}

export type ThreadGateState =
  | { kind: "evidence"; runId: string; evidence: ThreadGateEvidence; unavailable?: boolean }
  | {
      kind: "running";
      title: string;
      elapsedLabel?: string;
      steps: readonly GateStep[];
      note?: string;
      canCancel?: boolean;
    }
  | {
      kind: "passed";
      title: string;
      elapsedLabel?: string;
      summary: string;
      checks: readonly GatePassedCheck[];
      canCommit?: boolean;
      canSeeFull?: boolean;
    }
  | {
      kind: "selected";
      statusLabel: string;
      countLabel: string;
      findings: readonly GateFinding[];
      selectedId: string | null;
      canCommitAnyway?: boolean;
      canAskAgentFix?: boolean;
    }
  | {
      kind: "error";
      title: string;
      message: string;
      exitCode?: number | null;
      canOpenProviders?: boolean;
      canRetry?: boolean;
      canCommitAnyway?: boolean;
      note?: string;
    };

export type GateHistoryOutcome = "passed" | "blocked" | "overridden" | "error";

export interface GateHistoryCounts {
  reviews: number;
  passed: number;
  blocked: number;
  overridden: number;
}

export interface GateHistoryEntry {
  id: string;
  title: string;
  branch: string;
  whenLabel: string;
  outcome: GateHistoryOutcome;
  exitCode?: number | null;
  log?: string;
  threadId?: string;
}

export interface GateHistorySummary {
  periodLabel: string;
  counts: GateHistoryCounts;
  entries: readonly GateHistoryEntry[];
  errorNotice?: {
    message: string;
    canOpenProviders?: boolean;
  };
}

export interface ThreadGateApi {
  read(threadId: string, signal?: AbortSignal, runId?: string): Promise<ThreadGateState | null>;
  readHistory?(signal?: AbortSignal): Promise<GateHistorySummary | null>;
  cancel?(threadId: string): Promise<void>;
  retry?(threadId: string): Promise<void>;
  commit?(threadId: string): Promise<void>;
  commitAnyway?(threadId: string): Promise<void>;
  seeFullReview?(threadId: string): Promise<void>;
  applyFix?(threadId: string, findingId: string): Promise<void>;
  dismissFinding?(threadId: string, findingId: string): Promise<void>;
  askAgentFix?(threadId: string): Promise<void>;
  selectFinding?(threadId: string, findingId: string): Promise<void>;
}
