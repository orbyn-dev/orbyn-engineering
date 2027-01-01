import type { ExplorerChange } from "../../generated/ExplorerChange";
import type { FileDiff } from "../../api/types";
import { CHIP_EXCERPT_LIMIT } from "../composer/composerContext";
import { gutterNumber, numberRows, parsePatch, splitRows, utf8Prefix, utf8Size, type DiffLine, type Row, type SplitPair } from "../../lib/diffPatch";

export { gutterNumber, numberRows, parsePatch, splitRows, type DiffLine, type Row, type SplitPair };

/** Byte and line thresholds for guarding huge diffs behind a preview slice. */
export const LARGE_DIFF_BYTES = 512 * 1024;
export const LARGE_DIFF_LINES = 6000;
const LARGE_DIFF_PREVIEW_BYTES = 128 * 1024;
const LARGE_DIFF_PREVIEW_LINES = 1500;

/** A diff over this many lines is cut after its first screen; Show anyway draws the rest. */
export const LINE_LIMIT = 2000;
/** A lock file shorter than this is shown as any other file is. */
export const LOCK_COLLAPSE = 200;

export const markers: Record<DiffLine["kind"], string | null> = {
  add: "Added",
  del: "Removed",
  hunk: null,
  ctx: null,
  meta: null,
};

/** What a hunk header says: the code it sits in, or the raw range when git names none. */
export function hunkLabel(text: string): string {
  const match = /^@@ [^@]*@@\s?(.*)$/.exec(text);
  return match?.[1] ? `@@ ${match[1]}` : text;
}

/** Drops changed pairs that differ only in spacing, as `git diff -w` would show them. */
export function withoutWhitespaceChanges(lines: DiffLine[]): DiffLine[] {
  const squash = (text: string) => text.slice(1).replace(/\s+/g, "");
  const out: DiffLine[] = [];
  for (let at = 0; at < lines.length; at += 1) {
    const line = lines[at];
    const next = lines[at + 1];
    if (line?.kind === "del" && next?.kind === "add" && squash(line.text) === squash(next.text)) {
      out.push({ kind: "ctx", text: ` ${next.text.slice(1)}` });
      at += 1;
    } else if (line) {
      out.push(line);
    }
  }
  return out;
}

/** Whether a diff row can participate in a line selection (numbered new-side lines or removed lines). */
export const isSelectableDiffRow = (row: Row | undefined): row is Row =>
  row !== undefined && (row.newNo !== null || row.line.kind === "del");

/**
 * The row position (`row.at`) where a selection's toolbar or comment form anchors: the last
 * selected row in `[start, end]` with a new-side line number, or `null` when only unnumbered
 * rows (such as deletions alone) are selected.
 */
export function diffSelectionAnchor(rows: readonly Row[], start: number, end: number): number | null {
  const low = Math.max(0, Math.min(start, end));
  const high = Math.min(rows.length - 1, Math.max(start, end));
  for (let at = high; at >= low; at -= 1) {
    const row = rows[at];
    if (row && row.newNo !== null) return row.at;
  }
  return null;
}

/**
 * The new-side text a diff comment covers: the added and unchanged rows from `start` to `end` (row
 * positions), as shown. Removed lines have no new number and stay out.
 */
export function diffCommentRange(rows: readonly Row[], start: number, end: number) {
  const covered = rows.slice(Math.min(start, end), Math.max(start, end) + 1).filter((row) => row.newNo !== null);
  const first = covered[0]?.newNo;
  const last = covered.at(-1)?.newNo;
  if (first == null || last == null) return null;
  const excerpt = covered.map((row) => row.line.text.slice(1)).join("\n");
  if (excerpt.length > CHIP_EXCERPT_LIMIT) return null;
  return { line: first, endLine: last, excerpt };
}

/**
 * Stable key for an unsaved review comment draft in a diff, scoped to thread, revision,
 * checkout, repository, file path, and target line range so switching lines never carries a draft over.
 */
export function diffCommentDraftKey(
  threadId: string,
  origin: string,
  cwd: string | undefined,
  repoId: string | undefined,
  path: string,
  start: number,
  end: number,
  range: { line: number; endLine: number } | null,
): string {
  const scope = `${threadId}\0${origin}\0${cwd ?? ""}\0${repoId ?? ""}\0${path}`;
  return range
    ? `${scope}\0line:${range.line}-${range.endLine}`
    : `${scope}\0row:${Math.min(start, end)}-${Math.max(start, end)}`;
}

/** Updates a keyed comment draft map without retaining empty entries. */
export function updateCommentDraft(
  prev: Readonly<Record<string, string>>,
  key: string | null,
  next: string,
): Readonly<Record<string, string>> {
  if (!key) return prev;
  if (next === "") {
    if (!(key in prev)) return prev;
    const copy = { ...prev };
    delete copy[key];
    return copy;
  }
  return prev[key] === next ? prev : { ...prev, [key]: next };
}

/** What kind of change a file is, for its letter. A copy is a file that is new here. */
export function changeOf(file: Pick<FileDiff, "status">): ExplorerChange {
  switch (file.status) {
    case "added":
    case "copied":
      return "added";
    case "deleted":
      return "deleted";
    case "renamed":
      return "renamed";
    case "conflicted":
      return "conflicted";
    default:
      return "modified";
  }
}

/** Git says a binary file differs without listing lines. */
export const isBinaryPatch = (patch: string) => /^Binary files .* differ$|^GIT binary patch$/m.test(patch);

/** A rename's old path and similarity, read from the header git wrote for it. */
export function renameOf(patch: string): { from: string; similarity: number | null } | null {
  const header = patch.slice(0, patch.search(/^@@/m) < 0 ? undefined : patch.search(/^@@/m));
  const from = /^rename from (.+)$/m.exec(header)?.[1];
  if (!from) return null;
  const similarity = /^similarity index (\d+)%$/m.exec(header)?.[1];
  return { from, similarity: similarity ? Number(similarity) : null };
}

/** Lock files and minified files start collapsed behind the same row as a huge diff; nobody reviews them line by line. */
const LOCK_FILES = new Set(["package-lock.json", "pnpm-lock.yaml", "yarn.lock", "Cargo.lock"]);
export const isLockFile = (path: string) => {
  const name = path.split("/").at(-1) ?? "";
  return LOCK_FILES.has(name) || /\.min\./.test(name);
};

/** How many of a file's lines are drawn: all after Show anyway, none for a long lock file, else the first screen. */
export const shownLimit = (count: number, path: string, full: boolean) =>
  full ? count : isLockFile(path) && count > LOCK_COLLAPSE ? 0 : Math.min(count, LINE_LIMIT);

/** One match of the find bar: the file it is in, the row inside that file's shown lines and where in the text. */
type FindHit = { path: string; row: number; start: number };

/** Every occurrence of `needle` in the text of the lines each file shows, in list order. Case does not matter. */
export function findHits(files: readonly { path: string; lines: readonly DiffLine[] }[], needle: string): FindHit[] {
  const wanted = needle.toLowerCase();
  if (wanted === "") return [];
  const hits: FindHit[] = [];
  for (const file of files) {
    file.lines.forEach((line, row) => {
      if (line.kind === "hunk") return;
      const text = line.text.slice(1).toLowerCase();
      for (let at = text.indexOf(wanted); at >= 0; at = text.indexOf(wanted, at + wanted.length)) {
        hits.push({ path: file.path, row, start: at });
      }
    });
  }
  return hits;
}

export interface PatchHeaderMeta {
  fromFile?: string;
  toFile?: string;
  renameFrom?: string;
  similarity?: number | null;
  modeNote?: string;
}

/** Extracts rename, file-mode, and `---`/`+++` header metadata from before the first hunk. */
export function extractHeaderMeta(patch: string): PatchHeaderMeta {
  const firstHunk = patch.search(/^@@/m);
  const head = firstHunk < 0 ? patch.slice(0, 4096) : patch.slice(0, Math.min(firstHunk, 4096));
  const lines = head.split("\n");
  const meta: PatchHeaderMeta = {};
  const renamed = renameOf(head);
  if (renamed) {
    meta.renameFrom = renamed.from;
    meta.similarity = renamed.similarity;
  }
  for (const line of lines) {
    if (line.startsWith("--- ")) meta.fromFile = line.slice(4).trim();
    else if (line.startsWith("+++ ")) meta.toFile = line.slice(4).trim();
    else if (line.startsWith("new file mode ")) meta.modeNote = `new file (${line.slice(14).trim()})`;
    else if (line.startsWith("deleted file mode ")) meta.modeNote = `deleted (${line.slice(18).trim()})`;
    else if (line.startsWith("new mode ")) meta.modeNote = `mode ${line.slice(9).trim()}`;
  }
  return meta;
}

/** Counts lines up to `LARGE_DIFF_LINES` without splitting a multi-megabyte string into an array. */
export function measurePatch(patch: string): { bytes: number; lines: number; exceedsLines: boolean } {
  const bytes = utf8Size(patch);
  let lines = bytes > 0 ? 1 : 0;
  let pos = -1;
  while ((pos = patch.indexOf("\n", pos + 1)) !== -1) {
    lines += 1;
    if (lines > LARGE_DIFF_LINES) {
      return { bytes, lines, exceedsLines: true };
    }
  }
  return { bytes, lines, exceedsLines: false };
}

/** Slices a large patch to a bounded preview window for initial render. */
export function previewSlice(patch: string): string {
  const capped = utf8Prefix(patch, LARGE_DIFF_PREVIEW_BYTES);
  let count = 0;
  let idx = -1;
  while (count < LARGE_DIFF_PREVIEW_LINES) {
    const next = capped.indexOf("\n", idx + 1);
    if (next === -1) return capped;
    idx = next;
    count += 1;
  }
  return capped.slice(0, idx);
}

const RAW_HEADER_RE = /^(?:diff --git |diff --cc |diff --combined |index |--- |\+\+\+ |old mode |new mode |new file mode |deleted file mode |rename from |rename to |similarity index |copy from |copy to |\* Unmerged path )/;

/**
 * Parses a patch into structured DiffLines. Standard patches use `parsePatch`;
 * headerless or combined-conflict patches fall back cleanly without miscoloring `---`/`+++`.
 */
export function parseDiffLinesSafe(patch: string): DiffLine[] {
  const standard = parsePatch(patch);
  if (standard.length > 0) return standard;
  if (!patch.trim()) return [];
  const raw = patch.split("\n");
  if (raw.at(-1) === "") raw.pop();
  return raw.map((text): DiffLine => {
    if (RAW_HEADER_RE.test(text)) return { kind: "meta", text };
    if (text.startsWith("@@")) return { kind: "hunk", text };
    if (text.startsWith("+")) return { kind: "add", text };
    if (text.startsWith("-")) return { kind: "del", text };
    if (text.startsWith("\\")) return { kind: "meta", text };
    return { kind: "ctx", text: text.startsWith(" ") ? text : ` ${text}` };
  });
}

/** Resolves the best 1-based new-file editor line for a clicked diff row (even on deletions). */
export function targetEditorLine(rows: readonly Row[], rowIndex: number): number {
  const row = rows[rowIndex];
  if (!row) return 1;
  if (row.newNo !== null) return row.newNo;
  for (let i = rowIndex + 1; i < rows.length; i += 1) {
    const candidate = rows[i]!;
    if (candidate.line.kind === "hunk") break;
    if (candidate.newNo !== null) return candidate.newNo;
  }
  for (let i = rowIndex - 1; i >= 0; i -= 1) {
    const candidate = rows[i]!;
    if (candidate.line.kind === "hunk") {
      const match = /^@@ -\d+(?:,\d+)? \+(\d+)/.exec(candidate.line.text);
      if (match?.[1]) return Math.max(1, Number(match[1]));
      break;
    }
    if (candidate.newNo !== null) return candidate.newNo;
  }
  return Math.max(1, row.oldNo ?? 1);
}
