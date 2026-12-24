import { useEffect, useState } from "react";
import { useStore } from "zustand";
import type { CodeSession } from "../../session/codeSession";

export interface ParsedQuickOpenQuery {
  fileQuery: string;
  line?: number;
  column?: number;
}

const LINE_COL_SUFFIX = /^(.*?):(\d+)(?::(\d+))?$/;

/** Parses `path:line` and `path:line:col` suffixes for Quick Open. */
export function parseQuickOpenQuery(raw: string): ParsedQuickOpenQuery {
  const trimmed = raw.trim();
  const match = LINE_COL_SUFFIX.exec(trimmed);
  if (!match) return { fileQuery: trimmed };
  const line = Math.max(1, Number(match[2]));
  const column = match[3] ? Math.max(1, Number(match[3])) : 1;
  return { fileQuery: match[1]!.trim(), line, column };
}

export interface FuzzyMatchResult {
  score: number;
  indices: number[];
}

/**
 * Case-insensitive subsequence matcher with word-boundary, basename,
 * consecutive-run, and path-length bonuses.
 */
export function fuzzyMatch(query: string, candidate: string): FuzzyMatchResult | null {
  const q = query.trim().toLowerCase();
  if (!q) return { score: 0, indices: [] };
  const lower = candidate.toLowerCase();
  const slash = candidate.lastIndexOf("/");
  const baseStart = slash + 1;

  // Prefer matching within the basename if all characters fit there, else full path.
  const attempt = (startAt: number): FuzzyMatchResult | null => {
    const indices: number[] = [];
    let qi = 0;
    let score = 0;
    let consecutive = 0;

    for (let ci = startAt; ci < lower.length && qi < q.length; ci += 1) {
      if (lower[ci] === q[qi]) {
        indices.push(ci);
        let bonus = 1;
        if (consecutive > 0) bonus += 8 + consecutive * 2;
        if (ci === 0 || ci === baseStart) bonus += 16;
        else {
          const prev = candidate[ci - 1]!;
          const curr = candidate[ci]!;
          if (prev === "/" || prev === "_" || prev === "-" || prev === ".") bonus += 12;
          else if (curr >= "A" && curr <= "Z" && prev >= "a" && prev <= "z") bonus += 10;
        }
        if (ci >= baseStart) bonus += 6;
        score += bonus;
        consecutive += 1;
        qi += 1;
      } else {
        consecutive = 0;
      }
    }
    if (qi !== q.length) return null;
    if (lower.slice(baseStart) === q) score += 80;
    else if (lower.slice(baseStart).startsWith(q)) score += 32;
    score -= candidate.length * 0.15;
    return { score, indices };
  };

  const baseHit = baseStart > 0 ? attempt(baseStart) : null;
  const fullHit = attempt(0);
  if (baseHit && fullHit) return baseHit.score >= fullHit.score ? baseHit : fullHit;
  return baseHit ?? fullHit;
}

interface PathIndexCache {
  version: number;
  paths: string[];
}

const sessionPathCache = new WeakMap<CodeSession, PathIndexCache>();
const MAX_INDEXED_PATHS = 250;
const MAX_INDEX_DEPTH = 2;

/** Lazily indexes workspace file paths via cached tree reads so Quick Open is populated immediately. */
export function useWorkspacePaths(session: CodeSession, enabled: boolean): string[] {
  const version = useStore(session.store, (s) => s.version);
  const cached = sessionPathCache.get(session);
  const [paths, setPaths] = useState<string[]>(() => (cached?.version === version ? cached.paths : []));

  useEffect(() => {
    if (!enabled || typeof session.api.tree !== "function") return;
    const existing = sessionPathCache.get(session);
    if (existing && existing.version === version) {
      setPaths(existing.paths);
      return;
    }
    const abort = new AbortController();
    const collected: string[] = [];

    async function indexTree() {
      const queue: Array<{ folder: string; depth: number }> = [{ folder: "", depth: 0 }];
      while (queue.length > 0 && collected.length < MAX_INDEXED_PATHS) {
        if (abort.signal.aborted) return;
        const next = queue.shift()!;
        let tree;
        try {
          tree = await session.api.tree(next.folder, abort.signal, "", false);
        } catch {
          continue;
        }
        if (abort.signal.aborted) return;
        for (const entry of tree.entries) {
          if (entry.change === "deleted" || entry.kind === "symlink") continue;
          if (entry.kind === "file") {
            collected.push(entry.path);
            if (collected.length >= MAX_INDEXED_PATHS) break;
          } else if (entry.kind === "directory" && next.depth < MAX_INDEX_DEPTH) {
            queue.push({ folder: entry.path, depth: next.depth + 1 });
          }
        }
      }
      if (!abort.signal.aborted) {
        sessionPathCache.set(session, { version, paths: collected });
        setPaths(collected);
      }
    }

    void indexTree();
    return () => abort.abort();
  }, [session, version, enabled]);

  return paths;
}
