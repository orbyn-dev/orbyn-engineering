import { utf8Prefix, utf8Size } from "../../../../lib/diffPatch";

/**
 * Bounded, never-freeze side-by-side line diff engine for save-conflict resolution (IDE-051).
 * Even for 32–64 MB drafts, slicing happens BEFORE splitting lines so the UI thread stays responsive.
 * Line comparisons always run on unclamped raw lines; display clamping happens only when emitting rows.
 */

export const CONFLICT_PREVIEW_BYTES = 200 * 1024;
export const CONFLICT_PREVIEW_LINES = 2000;
export const CONFLICT_MAX_EXPANDED_BYTES = 1024 * 1024;
export const CONFLICT_MAX_EXPANDED_LINES = 10000;
export const MAX_LINE_DISPLAY_CHARS = 4000;
const CONFLICT_LCS_MAX_MIDDLE = 900;

export type ConflictRowKind = "equal" | "modified" | "added" | "removed";
export type EolStyle = "CRLF" | "LF" | "Mixed" | "None";

export interface ConflictRow {
  kind: ConflictRowKind;
  /** Left column: your unsaved draft (display-clamped). */
  draftLineNo: number | null;
  draftText: string | null;
  /** Right column: current content on disk (display-clamped). */
  diskLineNo: number | null;
  diskText: string | null;
  /** True when both sides share the same visible display prefix and differ only past MAX_LINE_DISPLAY_CHARS. */
  differsBeyondClamp?: boolean;
}

export interface ConflictDiffResult {
  rows: ConflictRow[];
  changedHunks: number;
  addedLines: number;
  removedLines: number;
  modifiedLines: number;
  truncated: boolean;
  canExpand: boolean;
  draftBytes: number;
  diskBytes: number;
  shownDraftLines: number;
  shownDiskLines: number;
  /** True when the bounded preview looks identical even though the full files differ later. */
  differsBeyondPreview: boolean;
  /** Non-null when draft and disk differ in line endings (CRLF vs LF). */
  lineEndingDiff: { draftEol: EolStyle; diskEol: EolStyle; onlyDifference: boolean } | null;
}

export function formatByteSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

function displayLine(line: string) {
  if (line.length <= MAX_LINE_DISPLAY_CHARS) return { prefix: line, text: line };
  // Iterate code points so the clamp and the omitted count agree for non-BMP text.
  let count = 0;
  let end = 0;
  for (const char of line) {
    if (++count <= MAX_LINE_DISPLAY_CHARS) end += char.length;
  }
  const prefix = line.slice(0, end);
  const omitted = count - MAX_LINE_DISPLAY_CHARS;
  return { prefix, text: omitted > 0 ? `${prefix}… (+${omitted.toLocaleString("en-US")} chars)` : line };
}

function detectEol(sample: string): EolStyle {
  let hasCrlf = false;
  let hasLf = false;
  for (let i = 0; i < sample.length; i += 1) {
    if (sample.charCodeAt(i) === 10) {
      if (i > 0 && sample.charCodeAt(i - 1) === 13) hasCrlf = true;
      else hasLf = true;
      if (hasCrlf && hasLf) return "Mixed";
    }
  }
  if (hasCrlf) return "CRLF";
  if (hasLf) return "LF";
  return "None";
}

function takeBoundedLines(
  text: string,
  bytes: number,
  maxBytes: number,
  maxLines: number,
): { rawLines: string[]; slice: string; truncated: boolean } {
  if (!text) return { rawLines: [], slice: "", truncated: false };
  const byteTruncated = bytes > maxBytes;
  let slice = byteTruncated ? utf8Prefix(text, maxBytes) : text;
  if (byteTruncated) {
    const lastNewline = slice.lastIndexOf("\n");
    if (lastNewline > 0) slice = slice.slice(0, lastNewline);
  }
  const raw = slice.replaceAll("\r\n", "\n").split("\n");
  if (raw.length > 0 && raw.at(-1) === "" && !byteTruncated) raw.pop();
  const lineTruncated = raw.length > maxLines;
  const kept = lineTruncated ? raw.slice(0, maxLines) : raw;
  return { rawLines: kept, slice, truncated: byteTruncated || lineTruncated };
}

type EditOp =
  | { kind: "equal"; draftIdx: number; diskIdx: number }
  | { kind: "del"; draftIdx: number }
  | { kind: "add"; diskIdx: number };

function lcsOps(
  draft: readonly string[],
  disk: readonly string[],
  dStart: number,
  dEnd: number,
  kStart: number,
  kEnd: number,
): EditOp[] {
  const n = dEnd - dStart;
  const m = kEnd - kStart;
  if (n === 0 && m === 0) return [];
  if (n === 0) {
    return Array.from({ length: m }, (_, j) => ({ kind: "add" as const, diskIdx: kStart + j }));
  }
  if (m === 0) {
    return Array.from({ length: n }, (_, i) => ({ kind: "del" as const, draftIdx: dStart + i }));
  }

  // Fallback for very large differing middles: O(N + M) index-paired diff keeps work strictly linear.
  if (n > CONFLICT_LCS_MAX_MIDDLE || m > CONFLICT_LCS_MAX_MIDDLE) {
    const ops: EditOp[] = [];
    const maxLen = Math.max(n, m);
    for (let i = 0; i < maxLen; i += 1) {
      const hasDraft = i < n;
      const hasDisk = i < m;
      if (hasDraft && hasDisk && draft[dStart + i] === disk[kStart + i]) {
        ops.push({ kind: "equal", draftIdx: dStart + i, diskIdx: kStart + i });
      } else {
        if (hasDraft) ops.push({ kind: "del", draftIdx: dStart + i });
        if (hasDisk) ops.push({ kind: "add", diskIdx: kStart + i });
      }
    }
    return ops;
  }

  // Compact flat Uint32Array DP table for LCS over the trimmed middle window.
  const cols = m + 1;
  const dp = new Uint32Array((n + 1) * cols);
  for (let i = n - 1; i >= 0; i -= 1) {
    const rowOff = i * cols;
    const nextOff = (i + 1) * cols;
    const a = draft[dStart + i];
    for (let j = m - 1; j >= 0; j -= 1) {
      if (a === disk[kStart + j]) {
        dp[rowOff + j] = dp[nextOff + j + 1]! + 1;
      } else {
        const down = dp[nextOff + j]!;
        const right = dp[rowOff + j + 1]!;
        dp[rowOff + j] = down >= right ? down : right;
      }
    }
  }

  const ops: EditOp[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (draft[dStart + i] === disk[kStart + j]) {
      ops.push({ kind: "equal", draftIdx: dStart + i, diskIdx: kStart + j });
      i += 1;
      j += 1;
    } else if (dp[(i + 1) * cols + j]! >= dp[i * cols + j + 1]!) {
      ops.push({ kind: "del", draftIdx: dStart + i });
      i += 1;
    } else {
      ops.push({ kind: "add", diskIdx: kStart + j });
      j += 1;
    }
  }
  while (i < n) {
    ops.push({ kind: "del", draftIdx: dStart + i });
    i += 1;
  }
  while (j < m) {
    ops.push({ kind: "add", diskIdx: kStart + j });
    j += 1;
  }
  return ops;
}

/**
 * Compute side-by-side aligned rows comparing `draft` (left: Your unsaved draft)
 * against `disk` (right: On disk), safely bounded for multi-megabyte conflicts.
 */
export function computeConflictDiff(
  draft: string,
  disk: string,
  options?: { maxBytes?: number; maxLines?: number },
): ConflictDiffResult {
  const maxBytes = options?.maxBytes ?? CONFLICT_PREVIEW_BYTES;
  const maxLines = options?.maxLines ?? CONFLICT_PREVIEW_LINES;
  const draftBytes = utf8Size(draft);
  const diskBytes = utf8Size(disk);

  const left = takeBoundedLines(draft, draftBytes, maxBytes, maxLines);
  const right = takeBoundedLines(disk, diskBytes, maxBytes, maxLines);
  const truncated = left.truncated || right.truncated;
  const canExpand =
    truncated && (maxBytes < CONFLICT_MAX_EXPANDED_BYTES || maxLines < CONFLICT_MAX_EXPANDED_LINES);

  const a = left.rawLines;
  const b = right.rawLines;

  // Trim identical prefix & suffix in O(N) over unclamped raw lines.
  let prefix = 0;
  const minLen = Math.min(a.length, b.length);
  while (prefix < minLen && a[prefix] === b[prefix]) prefix += 1;

  let suffix = 0;
  while (
    suffix < minLen - prefix
    && a[a.length - 1 - suffix] === b[b.length - 1 - suffix]
  ) {
    suffix += 1;
  }

  const rows: ConflictRow[] = [];
  for (let i = 0; i < prefix; i += 1) {
    const shown = displayLine(a[i]!).text;
    rows.push({
      kind: "equal",
      draftLineNo: i + 1,
      draftText: shown,
      diskLineNo: i + 1,
      diskText: shown,
    });
  }

  const midOps = lcsOps(a, b, prefix, a.length - suffix, prefix, b.length - suffix);
  let pendingDel: number[] = [];
  let pendingAdd: number[] = [];
  let addedLines = 0;
  let removedLines = 0;
  let modifiedLines = 0;

  const flushRun = () => {
    const pairs = Math.max(pendingDel.length, pendingAdd.length);
    for (let idx = 0; idx < pairs; idx += 1) {
      const dIdx = pendingDel[idx];
      const kIdx = pendingAdd[idx];
      if (dIdx !== undefined && kIdx !== undefined) {
        modifiedLines += 1;
        const draftLine = displayLine(a[dIdx]!);
        const diskLine = displayLine(b[kIdx]!);
        const differsBeyondClamp = draftLine.prefix === diskLine.prefix;
        rows.push({
          kind: "modified",
          draftLineNo: dIdx + 1,
          draftText: draftLine.text,
          diskLineNo: kIdx + 1,
          diskText: diskLine.text,
          ...(differsBeyondClamp ? { differsBeyondClamp: true } : {}),
        });
      } else if (dIdx !== undefined) {
        removedLines += 1;
        rows.push({
          kind: "removed",
          draftLineNo: dIdx + 1,
          draftText: displayLine(a[dIdx]!).text,
          diskLineNo: null,
          diskText: null,
        });
      } else if (kIdx !== undefined) {
        addedLines += 1;
        rows.push({
          kind: "added",
          draftLineNo: null,
          draftText: null,
          diskLineNo: kIdx + 1,
          diskText: displayLine(b[kIdx]!).text,
        });
      }
    }
    pendingDel = [];
    pendingAdd = [];
  };

  for (const op of midOps) {
    if (op.kind === "equal") {
      flushRun();
      const shown = displayLine(a[op.draftIdx]!).text;
      rows.push({
        kind: "equal",
        draftLineNo: op.draftIdx + 1,
        draftText: shown,
        diskLineNo: op.diskIdx + 1,
        diskText: shown,
      });
    } else if (op.kind === "del") {
      if (pendingAdd.length > 0) flushRun();
      pendingDel.push(op.draftIdx);
    } else {
      pendingAdd.push(op.diskIdx);
    }
  }
  flushRun();

  for (let s = suffix; s > 0; s -= 1) {
    const dIdx = a.length - s;
    const kIdx = b.length - s;
    const shown = displayLine(a[dIdx]!).text;
    rows.push({
      kind: "equal",
      draftLineNo: dIdx + 1,
      draftText: shown,
      diskLineNo: kIdx + 1,
      diskText: shown,
    });
  }

  let changedHunks = 0;
  let inChange = false;
  for (const row of rows) {
    if (row.kind !== "equal") {
      if (!inChange) {
        changedHunks += 1;
        inChange = true;
      }
    } else {
      inChange = false;
    }
  }

  const draftEol = detectEol(left.slice);
  const diskEol = detectEol(right.slice);
  const eolOnlyOnFull =
    !truncated
    && changedHunks === 0
    && draft !== disk
    && draft.replace(/\r\n|\r/g, "\n") === disk.replace(/\r\n|\r/g, "\n");
  const lineEndingDiff =
    draftEol !== diskEol || eolOnlyOnFull
      ? { draftEol, diskEol, onlyDifference: eolOnlyOnFull }
      : null;

  const differsBeyondPreview = truncated && changedHunks === 0 && draft !== disk;

  return {
    rows,
    changedHunks,
    addedLines,
    removedLines,
    modifiedLines,
    truncated,
    canExpand,
    draftBytes,
    diskBytes,
    shownDraftLines: a.length,
    shownDiskLines: b.length,
    differsBeyondPreview,
    lineEndingDiff,
  };
}
