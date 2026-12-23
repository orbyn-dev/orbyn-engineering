const DELEGATION_PREAMBLE_RE = /^You are Crew bot\b[\s\S]*?\n\s*Task:\s*\n/i;
const WORKER_BRIEF_BLOCK_RE = /<crew-worker-brief\b[\s\S]*?(?:<\/crew-worker-brief>|$)/gi;
const INTERNAL_BRIEF_LINE_RE =
  /^\s*(?:(?:ownership|allowed_scope|dependencies|last_result|changes_since_read|shared_facts|evidence_gaps|next_action|lookup)\s*:|brief_stale\b|.*\blease\s*[:=]\s*service_enforced\b|.*\blast_result_unavailable\b).*$/i;

export interface ParsedWorkerPrompt {
  /** Clean human-readable task text shown in the Worker Drawer stream. */
  task: string;
  /** Original raw prompt/brief for opt-in "Inspect prompt" disclosure, or null if plain user text. */
  rawPrompt: string | null;
}

/**
 * Separates human-readable worker task instructions from internal Crew delegation preambles,
 * `<crew-worker-brief>` XML blocks, and internal brief telemetry headers so raw prompt plumbing
 * never leaks into the default Worker Drawer chat stream.
 */
export function parseWorkerPrompt(raw: string): ParsedWorkerPrompt {
  const trimmed = raw.trim();
  if (!trimmed) return { task: "", rawPrompt: null };

  let stripped = trimmed;
  let hadInternal = false;

  if (DELEGATION_PREAMBLE_RE.test(stripped)) {
    stripped = stripped.replace(DELEGATION_PREAMBLE_RE, "");
    hadInternal = true;
  }

  if (WORKER_BRIEF_BLOCK_RE.test(stripped)) {
    WORKER_BRIEF_BLOCK_RE.lastIndex = 0;
    stripped = stripped.replace(WORKER_BRIEF_BLOCK_RE, "");
    hadInternal = true;
  }
  WORKER_BRIEF_BLOCK_RE.lastIndex = 0;

  const lines = stripped.split("\n");
  const keptLines: string[] = [];
  for (const line of lines) {
    if (INTERNAL_BRIEF_LINE_RE.test(line)) {
      hadInternal = true;
      continue;
    }
    keptLines.push(line);
  }

  const task = keptLines
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();

  if (!hadInternal) {
    return { task: trimmed, rawPrompt: null };
  }

  return {
    task,
    rawPrompt: trimmed,
  };
}

/** Strips internal Crew delegation boilerplate and `<crew-worker-brief>` XML from worker text. */
export function stripDelegationPreamble(text: string): string {
  return parseWorkerPrompt(text).task;
}
