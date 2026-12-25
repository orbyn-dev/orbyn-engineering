import { useEffect, useRef, useState, type RefObject } from "react";
import type { Row } from "./diffModel";

const HIGHLIGHT_LINE_CAP = 1500;

export type DiffHighlightToken = {
  content: string;
  color?: string;
};

export type DiffHighlighter = (code: string, lang: string) => Promise<DiffHighlightToken[][] | null>;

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

function collectHostRanges(host: HTMLElement, tokensByRow: ReadonlyMap<number, DiffHighlightToken[]>): Map<string, Range[]> {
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
 * Applies syntax highlighting to mounted DiffPatch lines via CSS Custom Highlight API
 * using per-instance tracking and virtual-scroll re-application so multiple panes coexist
 * cleanly and virtualized rows stay highlighted without mutating React-owned DOM nodes.
 */
export function useDiffSyntaxHighlights(
  hostRef: RefObject<HTMLDivElement | null>,
  path: string,
  binary: boolean,
  rows: readonly Row[],
  reapplyDeps: readonly unknown[],
  highlightCode?: DiffHighlighter,
) {
  const [tokensByRow, setTokensByRow] = useState<ReadonlyMap<number, DiffHighlightToken[]> | null>(null);
  const instanceIdRef = useRef<symbol | null>(null);
  if (instanceIdRef.current === null) instanceIdRef.current = Symbol("orbyn-diff-hl");

  useEffect(() => {
    const ext = path.split(".").pop()?.toLowerCase() ?? "";
    if (!highlightCode || !ext || binary || rows.length === 0 || rows.length > HIGHLIGHT_LINE_CAP || !supportsCssHighlights()) {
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
    void highlightCode(source, ext)
      .then((tokenized) => {
        if (cancelled) return;
        if (!tokenized) {
          setTokensByRow(null);
          return;
        }
        const map = new Map<number, DiffHighlightToken[]>();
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
  }, [highlightCode, path, binary, rows]);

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
    const scroller = host.closest<HTMLElement>(".ide-diff-scroll, .x2main");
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
