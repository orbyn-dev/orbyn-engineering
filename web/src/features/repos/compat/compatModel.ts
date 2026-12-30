import type { StatusPillTone } from "../../../ui/native";
import type { CompatOrder, CompatPairKind, CompatPairOutcome } from "../contract";

export const OUTCOME_META: Record<CompatPairOutcome, { label: string; tone: StatusPillTone }> = {
  pending: { label: "Pending", tone: "idle" },
  running: { label: "Running", tone: "working" },
  pass: { label: "Pass", tone: "done" },
  contract_fail: { label: "Contract fail", tone: "failed" },
  timeout: { label: "Timeout", tone: "failed" },
  missing_tool: { label: "Missing tool", tone: "failed" },
  cancelled: { label: "Cancelled", tone: "waiting" },
  error: { label: "Error", tone: "failed" },
  unknown: { label: "Unknown", tone: "waiting" },
};

export const ORDER_META: Record<CompatOrder, { label: string; tone: StatusPillTone }> = {
  client_first: { label: "Client first", tone: "done" },
  service_first: { label: "Service first", tone: "done" },
  either_order: { label: "Either order", tone: "done" },
  blocked: { label: "Blocked", tone: "failed" },
  unknown: { label: "Unknown", tone: "waiting" },
};

export const PAIR_META: Record<CompatPairKind, { title: string; roleHint: string }> = {
  current_current: { title: "Current × Current", roleHint: "Baseline" },
  current_candidate: { title: "Current × Candidate", roleHint: "Client first" },
  candidate_current: { title: "Candidate × Current", roleHint: "Service first" },
  candidate_candidate: { title: "Candidate × Candidate", roleHint: "Target" },
};

export function shortSha(sha: string): string {
  return sha.slice(0, 7);
}

/** Splits an explicitly typed argv string into tokens without invoking a shell. */
export function parseCompatCommand(raw: string): string[] | null {
  const args: string[] = [];
  let current = "";
  let quote: '"' | "'" | null = null;
  let inToken = false;

  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i]!;
    if (quote !== null) {
      if (ch === quote) {
        quote = null;
      } else {
        current += ch;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      inToken = true;
    } else if (/\s/.test(ch)) {
      if (inToken) {
        args.push(current);
        current = "";
        inToken = false;
      }
    } else {
      current += ch;
      inToken = true;
    }
  }
  if (quote !== null) return null;
  if (inToken) args.push(current);
  return args.length > 0 && args[0]!.trim().length > 0 ? args : null;
}

export function formatDurationMs(durationMs: number | null): string | null {
  if (durationMs === null) return null;
  if (durationMs < 1000) return `${durationMs}ms`;
  return `${(durationMs / 1000).toFixed(1)}s`;
}
