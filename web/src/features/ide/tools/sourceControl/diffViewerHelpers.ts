import { useEffect, useRef, useState, type RefObject } from "react";
import { highlight, type Token } from "../../../content";
import { parsePatch, renameOf, type DiffLine, type Row } from "../../../panels";

export const LARGE_DIFF_BYTES = 512 * 1024;
export const LARGE_DIFF_LINES = 6000;
const LARGE_DIFF_PREVIEW_BYTES = 128 * 1024;
const LARGE_DIFF_PREVIEW_LINES = 1500;
const HIGHLIGHT_LINE_CAP = 1500;

const HIGHLIGHT_NAMES: Record<string, string> = {
  "var(--code-comment)": "ide-diff-comment",
  "var(--code-string)": "ide-diff-string",
  "var(--code-number)": "ide-diff-number",
  "var(--code-keyword)": "ide-diff-keyword",
  "var(--code-function)": "ide-diff-function",
  "var(--code-type)": "ide-diff-type",
};

const ALL_HIGHLIGHT_KEYS = Object.values(HIGHLIGHT_NAMES);

/** Per-instance highlight ranges so multiple mounted diff panes never clobber one another. */
const instanceBuckets = new Map<symbol, Map<string, Range[]>>();

export interface PatchHeaderMeta {
  fromFile?: string;
  toFile?: string;
  renameFrom?: string;
  similarity?: number | null;
  modeNote?: string;
}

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

const utf8 = new TextEncoder();

/** Count UTF-8 bytes with bounded scratch storage. */
function patchBytes(patch: string): number {
  const buffer = new Uint8Array(Math.min(patch.length * 3, LARGE_DIFF_PREVIEW_BYTES));
  let bytes = 0;
  let offset = 0;
  while (offset < patch.length) {
    const { read, written } = utf8.encodeInto(patch.slice(offset), buffer);
    bytes += written;
    offset += read;
  }
  return bytes;
}

/** Count lines up to a cap without splitting a multi-megabyte string into an array. */
export function measurePatch(patch: string): { bytes: number; lines: number; exceedsLines: boolean } {
  const bytes = patchBytes(patch);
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

export function previewSlice(patch: string): string {
  // encodeInto stops at the last complete code point that fits the byte budget.
  const { read } = utf8.encodeInto(patch, new Uint8Array(LARGE_DIFF_PREVIEW_BYTES));
  const capped = patch.slice(0, read);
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
 * Parse a patch into structured DiffLines. Standard patches use the shared `parsePatch`;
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

function findCodeTextNode(codeEl: HTMLElement): Text | null {
  for (const child of codeEl.childNodes) {
    if (child.nodeType === Node.TEXT_NODE && child.textContent !== null) {
      return child as Text;
    }
  }
  return null;
}

function supportsCssHighlights(): boolean {
  return typeof CSS !== "undefined" && "highlights" in CSS && typeof Highlight !== "undefined";
}

function syncGlobalHighlights() {
  if (!supportsCssHighlights()) return;
  const registry = (CSS as unknown as { highlights: Map<string, unknown> }).highlights;
  for (const name of ALL_HIGHLIGHT_KEYS) {
    const merged: Range[] = [];
    for (const buckets of instanceBuckets.values()) {
      const list = buckets.get(name);
      if (list) {
        for (const range of list) {
          if (range.startContainer.isConnected) merged.push(range);
        }
      }
    }
    if (merged.length > 0) registry.set(name, new Highlight(...merged));
    else registry.delete(name);
  }
}

function collectHostRanges(host: HTMLElement, tokensByRow: ReadonlyMap<number, Token[]>): Map<string, Range[]> {
  const buckets = new Map<string, Range[]>();
  const rowNodes = host.querySelectorAll<HTMLElement>(".d2 .l[data-row]");
  for (const rowEl of rowNodes) {
    if (!rowEl.isConnected) continue;
    const rowIndex = Number(rowEl.dataset.row);
    const tokens = tokensByRow.get(rowIndex);
    if (!tokens) continue;
    const codeEl = rowEl.querySelector<HTMLElement>("code");
    const textNode = codeEl ? findCodeTextNode(codeEl) : null;
    if (!textNode || !textNode.isConnected) continue;
    const maxOffset = textNode.textContent?.length ?? 0;
    let cursor = 0;
    for (const token of tokens) {
      const end = Math.min(cursor + token.content.length, maxOffset);
      const highlightName = token.color ? HIGHLIGHT_NAMES[token.color] : undefined;
      if (highlightName && end > cursor) {
        const range = new Range();
        range.setStart(textNode, cursor);
        range.setEnd(textNode, end);
        const list = buckets.get(highlightName);
        if (list) list.push(range);
        else buckets.set(highlightName, [range]);
      }
      cursor = end;
    }
  }
  return buckets;
}

/**
 * Applies Shiki syntax highlighting to mounted DiffPatch lines via CSS Custom Highlight API
 * using per-instance tracking and virtual-scroll re-application so multiple panes coexist
 * cleanly and virtualized rows stay highlighted without mutating React-owned DOM nodes.
 */
export function useDiffSyntaxHighlights(
  hostRef: RefObject<HTMLDivElement | null>,
  path: string,
  binary: boolean,
  rows: readonly Row[],
  reapplyDeps: readonly unknown[],
) {
  const [tokensByRow, setTokensByRow] = useState<ReadonlyMap<number, Token[]> | null>(null);
  const instanceIdRef = useRef<symbol | null>(null);
  if (instanceIdRef.current === null) instanceIdRef.current = Symbol("ide-diff-hl");

  useEffect(() => {
    const ext = path.split(".").pop()?.toLowerCase() ?? "";
    if (!ext || binary || rows.length === 0 || rows.length > HIGHLIGHT_LINE_CAP || !supportsCssHighlights()) {
      setTokensByRow(null);
      return;
    }
    let cancelled = false;
    const codeRows = rows.filter(
      (row) => row.line.kind === "add" || row.line.kind === "del" || row.line.kind === "ctx",
    );
    if (codeRows.length === 0) {
      setTokensByRow(null);
      return;
    }
    const source = codeRows.map((row) => row.line.text.slice(1)).join("\n");
    void highlight(source, ext)
      .then((tokenized) => {
        if (cancelled) return;
        if (!tokenized) {
          setTokensByRow(null);
          return;
        }
        const map = new Map<number, Token[]>();
        for (let i = 0; i < codeRows.length && i < tokenized.length; i += 1) {
          map.set(codeRows[i]!.at, tokenized[i]!);
        }
        setTokensByRow(map);
      })
      .catch(() => {
        if (!cancelled) setTokensByRow(null);
      });
    return () => {
      cancelled = true;
    };
  }, [path, binary, rows]);

  const depKey = reapplyDeps.map(String).join("|");
  useEffect(() => {
    const id = instanceIdRef.current!;
    const host = hostRef.current;
    if (!host || !tokensByRow || !supportsCssHighlights()) {
      instanceBuckets.delete(id);
      syncGlobalHighlights();
      return;
    }

    let rafId = 0;
    const apply = () => {
      rafId = 0;
      const currentHost = hostRef.current;
      if (!currentHost || !currentHost.isConnected) {
        instanceBuckets.delete(id);
      } else {
        instanceBuckets.set(id, collectHostRanges(currentHost, tokensByRow));
      }
      syncGlobalHighlights();
    };
    const schedule = () => {
      if (rafId !== 0) return;
      rafId = typeof requestAnimationFrame === "function" ? requestAnimationFrame(apply) : 0;
      if (rafId === 0) apply();
    };

    apply();

    const observer = typeof MutationObserver !== "undefined" ? new MutationObserver(schedule) : null;
    observer?.observe(host, { childList: true, subtree: true });
    const scroller = host.closest<HTMLElement>(".ide-diff-scroll");
    scroller?.addEventListener("scroll", schedule, { passive: true });

    return () => {
      if (rafId !== 0 && typeof cancelAnimationFrame === "function") cancelAnimationFrame(rafId);
      observer?.disconnect();
      scroller?.removeEventListener("scroll", schedule);
      instanceBuckets.delete(id);
      syncGlobalHighlights();
    };
  }, [hostRef, tokensByRow, depKey]);
}
