import { canSendPersonKey } from "../../../../api/personKey";
import type { SearchHit } from "../../../../generated/SearchHit";
import { errorText, hasConflict, type CodeSession } from "../../session/codeSession";

export const MAX_REGEX_LINE_CHARS = 20_000;

export interface SearchOptions {
  matchCase: boolean;
  wholeWord: boolean;
  useRegex: boolean;
  include: string;
  exclude: string;
}

export interface ProcessedHit extends SearchHit {
  column: number;
  spans: readonly [number, number][];
}

export interface FileSearchGroup {
  path: string;
  hits: ProcessedHit[];
}

export interface ReplaceAllScope {
  query: string;
  replacement: string;
  options: SearchOptions;
  regex: RegExp;
  groups: readonly FileSearchGroup[];
  signature: string;
}

export function searchOptionsEqual(a: SearchOptions, b: SearchOptions): boolean {
  return a.matchCase === b.matchCase
    && a.wholeWord === b.wholeWord
    && a.useRegex === b.useRegex
    && a.include === b.include
    && a.exclude === b.exclude;
}

export function buildReplaceAllSignature(
  query: string,
  replacement: string,
  options: SearchOptions,
  groups: readonly FileSearchGroup[],
  truncated = false,
): string {
  const optsKey = [
    query,
    replacement,
    options.matchCase ? "1" : "0",
    options.wholeWord ? "1" : "0",
    options.useRegex ? "1" : "0",
    options.include,
    options.exclude,
    truncated ? "1" : "0",
  ].join("\u0001");
  const groupKey = groups
    .map((group) => `${group.path}\u0002${group.hits.map((hit) => `${hit.line}:${hit.text}`).join("\u0003")}`)
    .join("\u0004");
  return `${optsKey}\u0000${groupKey}`;
}

export function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function readBraceQuantifier(pattern: string, start: number): { end: number; repeatable: boolean } | null {
  if (pattern[start] !== "{") return null;
  const close = pattern.indexOf("}", start + 1);
  if (close < 0) return null;
  const body = pattern.slice(start + 1, close);
  const match = /^(\d+)(?:,(\d*))?$/.exec(body);
  if (!match) return null;
  const min = Number(match[1]);
  const hasComma = match[2] !== undefined;
  const max = !hasComma ? min : match[2] === "" ? Infinity : Number(match[2]);
  return { end: close, repeatable: max > 1 };
}

/**
 * Static ReDoS guard: rejects patterns containing a quantified group that itself holds
 * an unbounded or multi-step quantifier (e.g. `(a+)+`, `(.+)*`, `(\w+)+`, `(a{2,})+`).
 */
export function hasUnsafeNestedQuantifiers(pattern: string): boolean {
  const stack: Array<{ hasRepeat: boolean }> = [];
  let inClass = false;
  let escaped = false;

  for (let i = 0; i < pattern.length; i += 1) {
    const ch = pattern[i]!;
    if (escaped) { escaped = false; continue; }
    if (ch === "\\") { escaped = true; continue; }
    if (ch === "[" && !inClass) { inClass = true; continue; }
    if (ch === "]" && inClass) { inClass = false; continue; }
    if (inClass) continue;

    if (ch === "(") {
      stack.push({ hasRepeat: false });
      continue;
    }
    if (ch === ")") {
      const closed = stack.pop();
      if (!closed) continue;
      const next = pattern[i + 1];
      let outerRepeatable = false;
      if (next === "+" || next === "*") {
        outerRepeatable = true;
        i += 1;
        if (pattern[i + 1] === "?") i += 1;
      } else if (next === "{") {
        const q = readBraceQuantifier(pattern, i + 1);
        if (q) {
          outerRepeatable = q.repeatable;
          i = q.end;
          if (pattern[i + 1] === "?") i += 1;
        }
      }
      if (outerRepeatable && closed.hasRepeat) return true;
      if (outerRepeatable || closed.hasRepeat) {
        for (const frame of stack) frame.hasRepeat = true;
      }
      continue;
    }

    if (ch === "+" || ch === "*") {
      for (const frame of stack) frame.hasRepeat = true;
      if (pattern[i + 1] === "?") i += 1;
    } else if (ch === "{") {
      const q = readBraceQuantifier(pattern, i);
      if (q) {
        if (q.repeatable) {
          for (const frame of stack) frame.hasRepeat = true;
        }
        i = q.end;
        if (pattern[i + 1] === "?") i += 1;
      }
    }
  }
  return false;
}

export function buildSearchRegex(
  query: string,
  opts: Pick<SearchOptions, "matchCase" | "wholeWord" | "useRegex">,
): { regex: RegExp | null; error: string } {
  if (!query) return { regex: null, error: "" };
  if (opts.useRegex && hasUnsafeNestedQuantifiers(query)) {
    return { regex: null, error: "Pattern has nested quantifiers that may be slow." };
  }
  const source = opts.useRegex ? query : escapeRegExp(query);
  const pattern = opts.wholeWord ? `\\b(?:${source})\\b` : source;
  const flags = opts.matchCase ? "g" : "gi";
  try {
    return { regex: new RegExp(pattern, flags), error: "" };
  } catch {
    return { regex: null, error: "Invalid regular expression." };
  }
}

function splitTopLevelAlternation(pattern: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let inClass = false;
  let escaped = false;
  let start = 0;
  for (let i = 0; i < pattern.length; i += 1) {
    const ch = pattern[i]!;
    if (escaped) { escaped = false; continue; }
    if (ch === "\\") { escaped = true; continue; }
    if (ch === "[" && !inClass) { inClass = true; continue; }
    if (ch === "]" && inClass) { inClass = false; continue; }
    if (!inClass) {
      if (ch === "(") depth += 1;
      else if (ch === ")" && depth > 0) depth -= 1;
      else if (ch === "|" && depth === 0) {
        parts.push(pattern.slice(start, i));
        start = i + 1;
      }
    }
  }
  parts.push(pattern.slice(start));
  return parts;
}

/** Advances past regex escape tokens with payloads (`\xHH`, `\uHHHH`, `\u{...}`, `\p{...}`, `\k<...>`, `\cX`). */
function advanceEscapeToken(branch: string, backslashIndex: number): number {
  const next = branch[backslashIndex + 1];
  if (!next) return backslashIndex;
  if (next === "x") {
    return /^[0-9a-fA-F]{2}/.test(branch.slice(backslashIndex + 2, backslashIndex + 4))
      ? backslashIndex + 3
      : backslashIndex + 1;
  }
  if (next === "u") {
    if (branch[backslashIndex + 2] === "{") {
      const close = branch.indexOf("}", backslashIndex + 3);
      return close >= 0 ? close : backslashIndex + 2;
    }
    return /^[0-9a-fA-F]{4}/.test(branch.slice(backslashIndex + 2, backslashIndex + 6))
      ? backslashIndex + 5
      : backslashIndex + 1;
  }
  if (next === "p" || next === "P") {
    if (branch[backslashIndex + 2] === "{") {
      const close = branch.indexOf("}", backslashIndex + 3);
      return close >= 0 ? close : backslashIndex + 2;
    }
    return backslashIndex + 1;
  }
  if (next === "k") {
    if (branch[backslashIndex + 2] === "<") {
      const close = branch.indexOf(">", backslashIndex + 3);
      return close >= 0 ? close : backslashIndex + 2;
    }
    return backslashIndex + 1;
  }
  if (next === "c") {
    return backslashIndex + 2 < branch.length ? backslashIndex + 2 : backslashIndex + 1;
  }
  return backslashIndex + 1;
}

function longestLiteralAnchor(branch: string): string {
  let best = "";
  let current = "";
  let inClass = false;
  let depth = 0;
  const flush = () => {
    if (current.length > best.length) best = current;
    current = "";
  };
  for (let i = 0; i < branch.length; i += 1) {
    const ch = branch[i]!;
    const next = branch[i + 1];
    if (ch === "\\") {
      if (!inClass && depth === 0 && next && /[.*+?^${}()|[\]\\/-]/.test(next)) {
        const afterNext = branch[i + 2];
        if (afterNext !== "?" && afterNext !== "*" && afterNext !== "{") {
          current += next;
        } else {
          flush();
        }
        i += 1;
      } else {
        flush();
        i = advanceEscapeToken(branch, i);
      }
      continue;
    }
    if (ch === "[" && !inClass) { inClass = true; flush(); continue; }
    if (ch === "]" && inClass) { inClass = false; continue; }
    if (inClass) continue;
    if (ch === "(") { depth += 1; flush(); continue; }
    if (ch === ")") { if (depth > 0) depth -= 1; flush(); continue; }
    if (depth > 0) continue;
    if (ch === "{") {
      flush();
      const close = branch.indexOf("}", i + 1);
      if (close >= 0) i = close;
      continue;
    }
    if (/[.^$*+?}|]/.test(ch)) { flush(); continue; }
    if (next === "?" || next === "*" || next === "{") { flush(); continue; }
    current += ch;
  }
  flush();
  return best;
}

/** Extracts literal backend query anchor(s) for regex searches, or `[query]` for plain text. */
export function extractSearchAnchors(query: string, useRegex: boolean): string[] {
  if (!query) return [];
  if (!useRegex) return [query];
  const branches = splitTopLevelAlternation(query);
  const anchors = branches.map(longestLiteralAnchor);
  if (anchors.some((anchor) => !anchor)) return [];
  return [...new Set(anchors)];
}

export function globToRegExp(glob: string): RegExp {
  const normalized = glob.trim().replaceAll("\\", "/").replace(/^\.\//, "");
  let out = "^";
  for (let i = 0; i < normalized.length; i += 1) {
    const ch = normalized[i]!;
    if (ch === "*" && normalized[i + 1] === "*") {
      if (normalized[i + 2] === "/") {
        out += "(?:.*/)?";
        i += 2;
      } else {
        out += ".*";
        i += 1;
      }
    } else if (ch === "*") {
      out += "[^/]*";
    } else if (ch === "?") {
      out += "[^/]";
    } else {
      out += escapeRegExp(ch);
    }
  }
  out += "$";
  return new RegExp(out, "i");
}

function parseGlobList(raw: string): Array<{ hasSlash: boolean; re: RegExp }> {
  return raw
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean)
    .map((pattern) => ({
      hasSlash: pattern.includes("/") || pattern.includes("\\"),
      re: globToRegExp(pattern),
    }));
}

export function matchesGlobList(path: string, include: string, exclude: string): boolean {
  const normalized = path.replaceAll("\\", "/");
  const base = normalized.split("/").at(-1) ?? normalized;
  const testPattern = (entry: { hasSlash: boolean; re: RegExp }) =>
    entry.hasSlash ? entry.re.test(normalized) : entry.re.test(base) || entry.re.test(normalized);

  const inc = parseGlobList(include);
  if (inc.length > 0 && !inc.some(testPattern)) return false;
  const exc = parseGlobList(exclude);
  if (exc.length > 0 && exc.some(testPattern)) return false;
  return true;
}

export function findLineMatches(text: string, regex: RegExp, maxSpans = 64): [number, number][] {
  const spans: [number, number][] = [];
  const re = new RegExp(regex.source, regex.flags.includes("g") ? regex.flags : regex.flags + "g");
  let match: RegExpExecArray | null;
  while ((match = re.exec(text)) !== null) {
    const len = match[0].length;
    if (len === 0) {
      re.lastIndex += 1;
      if (re.lastIndex > text.length) break;
      continue;
    }
    spans.push([match.index, match.index + len]);
    if (spans.length >= maxSpans) break;
  }
  return spans;
}

function countLineMatches(text: string, regex: RegExp): number {
  const re = new RegExp(regex.source, regex.flags.includes("g") ? regex.flags : regex.flags + "g");
  let count = 0;
  let match: RegExpExecArray | null;
  while ((match = re.exec(text)) !== null) {
    if (match[0].length === 0) {
      re.lastIndex += 1;
      if (re.lastIndex > text.length) break;
      continue;
    }
    count += 1;
  }
  return count;
}

export function processAndGroupHits(
  hits: readonly SearchHit[],
  query: string,
  opts: SearchOptions,
): { groups: FileSearchGroup[]; totalLines: number; regex: RegExp | null; regexError: string; skippedLongLines: boolean } {
  const { regex, error } = buildSearchRegex(query, opts);
  if (!regex || error) return { groups: [], totalLines: 0, regex: null, regexError: error, skippedLongLines: false };

  const byFile = new Map<string, ProcessedHit[]>();
  let totalLines = 0;
  let skippedLongLines = false;

  for (const hit of hits) {
    if (!matchesGlobList(hit.path, opts.include, opts.exclude)) continue;
    if (opts.useRegex && hit.text.length > MAX_REGEX_LINE_CHARS) {
      skippedLongLines = true;
      continue;
    }
    const spans = findLineMatches(hit.text, regex);
    const truncatedOverflow = !opts.useRegex && !opts.matchCase && !opts.wholeWord && hit.text.length >= 512;
    if (spans.length === 0 && !truncatedOverflow) continue;
    const column = spans[0] ? spans[0][0] + 1 : 1;
    const processed: ProcessedHit = { ...hit, column, spans };
    const list = byFile.get(hit.path);
    if (list) list.push(processed);
    else byFile.set(hit.path, [processed]);
    totalLines += 1;
  }

  const groups: FileSearchGroup[] = [];
  for (const [path, fileHits] of byFile) {
    groups.push({ path, hits: fileHits });
  }
  return { groups, totalLines, regex, regexError: "", skippedLongLines };
}

export function replaceLineText(line: string, regex: RegExp, replacement: string, useRegex: boolean): string {
  const re = new RegExp(regex.source, regex.flags.includes("g") ? regex.flags : regex.flags + "g");
  return useRegex ? line.replace(re, replacement) : line.replace(re, () => replacement);
}

/** Replaces matches line-by-line preserving exact `\r\n`, `\n`, and `\r` endings with accurate counts. */
export function replaceInFullFileText(
  content: string,
  regex: RegExp,
  replacement: string,
  useRegex: boolean,
): { text: string; count: number; skippedLongLines: boolean } {
  let count = 0;
  let skippedLongLines = false;
  let out = "";
  let pos = 0;
  const len = content.length;
  while (pos <= len) {
    let end = pos;
    while (end < len && content.charCodeAt(end) !== 10 && content.charCodeAt(end) !== 13) end += 1;
    const line = content.slice(pos, end);
    if (useRegex && line.length > MAX_REGEX_LINE_CHARS) {
      skippedLongLines = true;
      out += line;
    } else {
      const matchesOnLine = countLineMatches(line, regex);
      if (matchesOnLine > 0) {
        count += matchesOnLine;
        out += replaceLineText(line, regex, replacement, useRegex);
      } else {
        out += line;
      }
    }
    if (end >= len) break;
    if (content.charCodeAt(end) === 13 && content.charCodeAt(end + 1) === 10) {
      out += "\r\n";
      pos = end + 2;
    } else {
      out += content[end]!;
      pos = end + 1;
    }
  }
  return { text: out, count, skippedLongLines };
}

const readLocked = (locked: boolean | (() => boolean)): boolean =>
  (typeof locked === "function" ? locked() : locked) || !canSendPersonKey();

/**
 * Safely replaces matches on one hit line by reading the full file (handles lines > 512 chars)
 * while respecting read-only, plain-browser, restoring-draft, and conflict guards.
 */
export async function replaceSingleHit(
  session: CodeSession,
  hit: ProcessedHit,
  regex: RegExp,
  replacement: string,
  useRegex: boolean,
  locked: boolean | (() => boolean),
): Promise<{ ok: boolean; error?: string }> {
  if (session.restoringDrafts().some((draft) => draft.file.path === hit.path)) {
    return { ok: false, error: "Wait for unsaved drafts to finish restoring before replacing." };
  }
  const existing = session.find(hit.path);
  if (existing && hasConflict(existing)) {
    return { ok: false, error: "Resolve the file conflict in this tab before replacing." };
  }
  await session.open(hit.path, true, { line: hit.line, column: hit.column }, true);
  const doc = session.find(hit.path);
  if (!doc || doc.file.read_only || readLocked(locked) || doc.file.binary || doc.file.truncated) {
    return { ok: false, error: "This file cannot be edited." };
  }
  if (hasConflict(doc)) {
    return { ok: false, error: "Resolve the file conflict in this tab before replacing." };
  }
  const lines = doc.text.split("\n");
  const rawLine = lines[hit.line - 1];
  if (rawLine === undefined) {
    return { ok: false, error: "This line changed on disk. Re-run search and try again." };
  }
  const hasCr = rawLine.endsWith("\r");
  const stripped = hasCr ? rawLine.slice(0, -1) : rawLine;
  if (useRegex && stripped.length > MAX_REGEX_LINE_CHARS) {
    return { ok: false, error: "This line is too long for regex replacement. Open the file to edit it." };
  }
  const previewMatches = stripped === hit.text || (hit.text.length >= 512 && stripped.startsWith(hit.text));
  if (!previewMatches || countLineMatches(stripped, regex) === 0) {
    return { ok: false, error: "This line changed. Open the file to edit it." };
  }
  lines[hit.line - 1] = replaceLineText(stripped, regex, replacement, useRegex) + (hasCr ? "\r" : "");
  session.update(hit.path, { text: lines.join("\n"), pinned: true });
  return { ok: true };
}

export interface ReplaceAllSummary {
  replacedMatches: number;
  modifiedFiles: number;
  skippedFiles: number;
  error?: string;
}

export async function replaceAllInFiles(
  session: CodeSession,
  groups: readonly FileSearchGroup[],
  regex: RegExp,
  replacement: string,
  useRegex: boolean,
  locked: boolean | (() => boolean),
): Promise<ReplaceAllSummary> {
  if (readLocked(locked)) {
    return { replacedMatches: 0, modifiedFiles: 0, skippedFiles: groups.length, error: "This checkout is read-only." };
  }
  let replacedMatches = 0;
  let modifiedFiles = 0;
  let skippedFiles = 0;
  let lastError: string | undefined;

  const applyToOpenDoc = (doc: NonNullable<ReturnType<CodeSession["find"]>>) => {
    if (doc.saving || doc.file.read_only || doc.file.binary || doc.file.truncated || hasConflict(doc)) {
      skippedFiles += 1;
      return;
    }
    const { text, count, skippedLongLines } = replaceInFullFileText(doc.text, regex, replacement, useRegex);
    if (skippedLongLines) lastError = "Skipped very long lines during regex replacement.";
    if (count > 0 && text !== doc.text) {
      session.update(doc.file.path, { text, pinned: true });
      replacedMatches += count;
      modifiedFiles += 1;
    }
  };

  for (let i = 0; i < groups.length; i += 1) {
    if (readLocked(locked)) {
      skippedFiles += groups.length - i;
      lastError = "Checkout became read-only. Stopped before modifying remaining files.";
      break;
    }
    const group = groups[i]!;
    if (session.restoringDrafts().some((draft) => draft.file.path === group.path)) {
      skippedFiles += 1;
      lastError = "Skipped files with unsaved drafts still restoring.";
      continue;
    }
    const openDoc = session.find(group.path);
    if (openDoc) {
      applyToOpenDoc(openDoc);
      continue;
    }
    try {
      const file = await session.api.read(group.path, undefined, true);
      if (readLocked(locked)) {
        skippedFiles += groups.length - i;
        lastError = "Checkout became read-only. Stopped before modifying remaining files.";
        break;
      }
      const openedNow = session.find(group.path);
      if (openedNow) {
        applyToOpenDoc(openedNow);
        continue;
      }
      if (file.read_only || file.binary || file.truncated) {
        skippedFiles += 1;
        continue;
      }
      const { text, count, skippedLongLines } = replaceInFullFileText(file.content, regex, replacement, useRegex);
      if (skippedLongLines) lastError = "Skipped very long lines during regex replacement.";
      if (count > 0 && text !== file.content) {
        await session.api.save({ path: group.path, content: text, base_revision: file.revision });
        replacedMatches += count;
        modifiedFiles += 1;
      }
    } catch (failure) {
      skippedFiles += 1;
      lastError = errorText(failure);
    }
  }

  if (modifiedFiles > 0) {
    session.store.setState((state) => ({ version: state.version + 1 }));
  }
  return { replacedMatches, modifiedFiles, skippedFiles, error: lastError };
}
