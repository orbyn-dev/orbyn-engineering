import type { Extension } from "@codemirror/state";
import { gutter, GutterMarker } from "@codemirror/view";
import type { FileDiff } from "../../../generated/FileDiff";

export type GitChangeKind = "added" | "modified" | "deleted";

const HUNK_HEADER = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/;

/**
 * Parses unified diff hunks into 1-based new-file line markers (`added`, `modified`, `deleted`).
 * Contiguous `-` followed by `+` lines are marked `modified`; pure `+` lines are `added`;
 * pure `-` lines anchor a `deleted` marker on the adjacent surviving line.
 */
export function parseUnifiedDiffLines(patch: string): Map<number, GitChangeKind> {
  const marks = new Map<number, GitChangeKind>();
  if (!patch) return marks;
  const lines = patch.split(/\r?\n/);
  let inHunk = false;
  let oldRemaining = 0;
  let newRemaining = 0;
  let hunkNewStart = 1;
  let hunkHasNoNewLines = false;
  let newLine = 1;
  let pendingDeletes = 0;
  let pendingAddStart = 0;
  let pendingAddCount = 0;

  const flushBlock = () => {
    if (pendingDeletes > 0 && pendingAddCount > 0) {
      for (let i = 0; i < pendingAddCount; i += 1) {
        marks.set(pendingAddStart + i, "modified");
      }
    } else if (pendingAddCount > 0) {
      for (let i = 0; i < pendingAddCount; i += 1) {
        marks.set(pendingAddStart + i, "added");
      }
    } else if (pendingDeletes > 0) {
      const anchor = hunkHasNoNewLines ? Math.max(1, hunkNewStart) : Math.max(1, newLine - 1);
      if (!marks.has(anchor)) marks.set(anchor, "deleted");
    }
    pendingDeletes = 0;
    pendingAddStart = 0;
    pendingAddCount = 0;
  };

  for (const raw of lines) {
    const hunkActive = inHunk && (oldRemaining > 0 || newRemaining > 0);
    if (!hunkActive) {
      const header = HUNK_HEADER.exec(raw);
      if (header) {
        flushBlock();
        inHunk = true;
        oldRemaining = header[2] === undefined ? 1 : Number(header[2]);
        hunkNewStart = Number(header[3]);
        newRemaining = header[4] === undefined ? 1 : Number(header[4]);
        hunkHasNoNewLines = newRemaining === 0;
        newLine = Math.max(1, hunkNewStart);
        continue;
      }
      if (raw.startsWith("+++") || raw.startsWith("---") || raw.startsWith("diff --git ")) {
        flushBlock();
        inHunk = false;
        continue;
      }
      continue;
    }

    if (raw.startsWith("\\")) continue;
    if (raw.startsWith("-") && oldRemaining > 0) {
      if (pendingAddCount > 0) flushBlock();
      pendingDeletes += 1;
      oldRemaining -= 1;
    } else if (raw.startsWith("+") && newRemaining > 0) {
      if (pendingAddCount === 0) pendingAddStart = newLine;
      pendingAddCount += 1;
      newLine += 1;
      newRemaining -= 1;
    } else if ((raw.startsWith(" ") || raw === "") && oldRemaining > 0 && newRemaining > 0) {
      flushBlock();
      newLine += 1;
      oldRemaining -= 1;
      newRemaining -= 1;
    } else {
      const header = HUNK_HEADER.exec(raw);
      if (header) {
        flushBlock();
        oldRemaining = header[2] === undefined ? 1 : Number(header[2]);
        hunkNewStart = Number(header[3]);
        newRemaining = header[4] === undefined ? 1 : Number(header[4]);
        hunkHasNoNewLines = newRemaining === 0;
        newLine = Math.max(1, hunkNewStart);
      } else {
        flushBlock();
        inHunk = false;
        oldRemaining = 0;
        newRemaining = 0;
      }
      continue;
    }

    if (oldRemaining <= 0 && newRemaining <= 0) {
      flushBlock();
      inHunk = false;
    }
  }
  flushBlock();
  return marks;
}

/** Merges staged + worktree diffs into per-file 1-based line gutter mark maps. */
export function mergeFileDiffMarks(
  diffs: readonly FileDiff[],
): Map<string, ReadonlyMap<number, GitChangeKind>> {
  const result = new Map<string, Map<number, GitChangeKind>>();
  for (const diff of diffs) {
    if (!diff || typeof diff.path !== "string" || typeof diff.patch !== "string") continue;
    const parsed = parseUnifiedDiffLines(diff.patch);
    if (parsed.size === 0) continue;
    let bucket = result.get(diff.path);
    if (!bucket) {
      bucket = new Map<number, GitChangeKind>();
      result.set(diff.path, bucket);
    }
    for (const [line, kind] of parsed) {
      const prev = bucket.get(line);
      if (!prev || prev === "deleted") bucket.set(line, kind);
      else if (prev !== kind) bucket.set(line, "modified");
    }
  }
  return result;
}

class GitLineMarker extends GutterMarker {
  readonly kind: GitChangeKind | "spacer";
  constructor(kind: GitChangeKind | "spacer") {
    super();
    this.kind = kind;
  }
  override eq(other: GutterMarker): boolean {
    return other instanceof GitLineMarker && other.kind === this.kind;
  }
  override toDOM(): HTMLElement {
    const el = document.createElement("span");
    el.className = this.kind === "spacer"
      ? "cm-git-marker-spacer"
      : `cm-git-marker cm-git-marker-${this.kind}`;
    if (this.kind !== "spacer") {
      el.setAttribute("aria-label", `Git ${this.kind}`);
      el.dataset.gitChange = this.kind;
    }
    return el;
  }
}

const ADDED_MARKER = new GitLineMarker("added");
const MODIFIED_MARKER = new GitLineMarker("modified");
const DELETED_MARKER = new GitLineMarker("deleted");
const SPACER_MARKER = new GitLineMarker("spacer");

/** Builds a CM6 gutter extension displaying crisp 3px VCS change bars for the active file. */
export function gitGutterExtension(marks: ReadonlyMap<number, GitChangeKind> | undefined): Extension {
  if (!marks || marks.size === 0) return [];
  return gutter({
    class: "cm-git-gutter",
    initialSpacer: () => SPACER_MARKER,
    lineMarker(view, line) {
      const lineNo = view.state.doc.lineAt(line.from).number;
      const kind = marks.get(lineNo);
      if (kind === "added") return ADDED_MARKER;
      if (kind === "modified") return MODIFIED_MARKER;
      if (kind === "deleted") return DELETED_MARKER;
      return null;
    },
  });
}
