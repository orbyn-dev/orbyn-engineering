/**
 * The mock's Settings › Secrets: the routes of `orbynd` (`/api/settings/secrets/...`) with the generated wire shapes.
 * It keeps the service's rules where a screen can see them (formats, limits, the plain-words errors, the broad-pattern
 * check) but not its engine: patterns run as JavaScript regular expressions. Secret-looking examples are the dotted
 * ones the screen shows, never a value.
 */
import type { PatternKind } from "../src/generated/PatternKind.ts";
import type { PatternScope } from "../src/generated/PatternScope.ts";
import type { RedactionLedger } from "../src/generated/RedactionLedger.ts";
import type { RedactionLedgerEntry } from "../src/generated/RedactionLedgerEntry.ts";
import type { RedactionPatternInput } from "../src/generated/RedactionPatternInput.ts";
import type { RedactionPatternTest } from "../src/generated/RedactionPatternTest.ts";
import type { RedactionPatternTestInput } from "../src/generated/RedactionPatternTestInput.ts";
import type { RedactionSettings } from "../src/generated/RedactionSettings.ts";
import type { MockResponse } from "./api.ts";

const FORMATS = [
  ["private_key", "Private key block", "-----BEGIN … PRIVATE KEY-----"],
  ["api_key", "API key", "sk-••••••••"],
  ["github_token", "GitHub token", "ghp_••••••••"],
  ["aws_access_key", "AWS access key", "AKIA••••••••"],
  ["aws_secret_key", "AWS secret key", "40 characters after an access key"],
  ["slack_token", "Slack token", "xoxb-••••••••"],
  ["bearer_token", "Bearer token", "Bearer ••••••••"],
  ["jwt", "JSON Web Token", "eyJ•••••.•••••.•••••"],
  ["named_value", "Environment values named like a secret", "KEY, TOKEN, SECRET, PASSWORD"],
] as const;

const LIMITS = { max_patterns: 50, max_name_chars: 60, max_pattern_chars: 200, max_sample_chars: 4000, max_context_lines: 200 };

/** Ordinary text, as in the service: a pattern that hides most of it hides what a person reads. */
const ORDINARY = [
  "Compiling orbyn-core v0.1.0", "Finished dev profile in 12.4s", "src/redaction/mod.rs:42: fn build() -> Result<()> {",
  "The quick brown fox jumps over the lazy dog.", "$ git status --short", " M web/src/SettingsPage.tsx", "running 14 tests",
  "test result: ok. 14 passed", "npm run check", "Listening on http://127.0.0.1:5391", "const total = items.length;", "Please review the change.",
];

interface StoredPattern { id: string; name: string; pattern: string; kind: PatternKind; applies_to: PatternScope }
type Problem = { message: string; position: number | null };

function compile(kind: PatternKind, pattern: string): RegExp | Problem {
  if (!pattern.trim()) return { message: "Enter a pattern.", position: null };
  if (pattern.length > LIMITS.max_pattern_chars) return { message: `A pattern holds at most ${LIMITS.max_pattern_chars} characters.`, position: null };
  if (kind === "text") {
    if (pattern.replaceAll("*", "").length < 3) return { message: "Spell out at least 3 characters besides *, so the pattern names something.", position: null };
    return new RegExp(pattern.split("*").map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("\\S*"), "g");
  }
  const open: number[] = [];
  let escaped = false;
  let inClass = false;
  for (let at = 0; at < pattern.length; at += 1) {
    const char = pattern[at];
    if (escaped) { escaped = false; continue; }
    if (char === "\\") escaped = true;
    else if (inClass) inClass = char !== "]";
    else if (char === "[") inClass = true;
    else if (char === "(") open.push(at);
    else if (char === ")" && !open.pop()) return { message: `This isn’t a valid pattern: the closing bracket at position ${at} has no group to close.`, position: at };
  }
  const unclosed = open.pop();
  if (unclosed !== undefined) return { message: `This isn’t a valid pattern: the group opened at position ${unclosed} is not closed.`, position: unclosed };
  try { return new RegExp(pattern, "g"); } catch { return { message: "This isn’t a valid pattern.", position: null }; }
}

const isProblem = (value: RegExp | Problem): value is Problem => !(value instanceof RegExp);
const spans = (regex: RegExp, text: string) => [...text.matchAll(regex)].filter((hit) => hit[0].length > 0).map((hit) => ({ start: hit.index, end: hit.index + hit[0].length }));
/** Characters of `lines` the pattern hides, and how many there are. */
const hidden = (regex: RegExp, lines: string[]): [number, number] => [
  lines.reduce((sum, line) => sum + spans(regex, line).reduce((n, span) => n + span.end - span.start, 0), 0),
  lines.reduce((sum, line) => sum + line.length, 0),
];

export function createSecretsMock(projects: () => { id: string; name: string }[]) {
  let terminal = true;
  let agents = true;
  let formatsOff = new Set<string>();
  let patterns: StoredPattern[] = [];
  let off = new Set<string>();
  let serial = 0;
  let ledgerEntries: RedactionLedgerEntry[] = [];

  const reset = () => { terminal = true; agents = true; formatsOff = new Set(); patterns = []; off = new Set(); serial = 0; ledgerEntries = []; };
  const seedLedger = (entries: RedactionLedgerEntry[]) => { ledgerEntries = [...entries]; };
  const pushSettingsEntry = (category: string, summary: string) => {
    serial += 1;
    ledgerEntries = [{
      id: `audit:${serial}`,
      at: new Date().toISOString(),
      source: "settings",
      thread_id: null,
      task_id: null,
      summary,
      category,
      hidden_count: 0,
    }, ...ledgerEntries];
  };

  const view = (): RedactionSettings => ({
    terminal, agents, crew_locked: true,
    formats: FORMATS.map(([id, label, example]) => ({ id, label, example, enabled: !formatsOff.has(id) })),
    // The list never carries a pattern's text: a pattern can be a secret itself.
    patterns: patterns.map(({ id, name, kind, applies_to }) => ({ id, name, kind, applies_to })),
    projects_off: projects().filter((project) => off.has(project.id)),
    limits: LIMITS,
  });
  const refuse = (code: string, message: string, detail: unknown = {}): MockResponse => ({ status: 422, body: { code, message, detail } });
  const notFound = (what: string): MockResponse => ({ status: 404, body: { code: "not_found", message: `${what} not found` } });

  function save(input: RedactionPatternInput, editing: string | null): MockResponse {
    const regex = compile(input.kind, input.pattern);
    if (isProblem(regex)) return refuse("invalid_pattern", regex.message, { position: regex.position });
    const name = input.name.trim();
    if (!name) return refuse("invalid_pattern", "Give the pattern a name.");
    if (patterns.some((entry) => entry.id !== editing && entry.name.toLowerCase() === name.toLowerCase())) return refuse("invalid_pattern", "A pattern with this name is already in the list.");
    if (!editing && patterns.length >= LIMITS.max_patterns) return refuse("invalid_pattern", `Orbyn keeps at most ${LIMITS.max_patterns} patterns. Remove one first.`);
    const [hit, total] = hidden(regex, ORDINARY);
    if (input.accept_broad !== true && hit * 100 >= total * 90) {
      return refuse("pattern_too_broad", `This would hide ${hit} of ${total} characters of the sample.`, { hidden_chars: hit, total_chars: total });
    }
    if (editing) {
      if (!patterns.some((entry) => entry.id === editing)) return notFound("pattern");
      patterns = patterns.map((entry) => (entry.id === editing ? { ...entry, name, pattern: input.pattern, kind: input.kind, applies_to: input.applies_to } : entry));
    } else {
      serial += 1;
      patterns = [...patterns, { id: `pattern-${serial}`, name, pattern: input.pattern, kind: input.kind, applies_to: input.applies_to }];
    }
    return { status: 200, body: view() };
  }

  function test(input: RedactionPatternTestInput): RedactionPatternTest {
    const regex = compile(input.kind, input.pattern);
    if (isProblem(regex)) return { problem: regex, matches: [], masked: "", hidden_chars: 0, total_chars: 0, broad: false };
    const sample = input.sample.slice(0, LIMITS.max_sample_chars);
    const found = spans(regex, sample);
    const context = (input.lines ?? []).slice(0, LIMITS.max_context_lines);
    const lines = context.length >= 10 ? context : ORDINARY;
    const [hit, total] = hidden(regex, lines);
    let masked = "";
    let utf16 = 0;
    for (const char of sample) {
      const end = utf16 + char.length;
      masked += found.some((span) => utf16 < span.end && end > span.start) ? "•" : char;
      utf16 = end;
    }
    return { problem: null, matches: found, masked, hidden_chars: hit, total_chars: total, broad: hit * 100 >= total * 90 };
  }

  function handle(method: string, path: string, body: unknown, params?: URLSearchParams): MockResponse {
    const [, , , , head, id, extra] = path.split("/");
    if (!head) return method === "GET" ? { status: 200, body: view() } : { status: 405, body: { code: "invalid_input", message: "Not allowed." } };
    if (head === "ledger" && method === "GET") {
      const threadId = params?.get("thread_id") ?? null;
      const limit = Number(params?.get("limit") ?? 50);
      const offset = Number(params?.get("offset") ?? 0);
      const filtered = threadId ? ledgerEntries.filter((entry) => entry.thread_id === threadId) : ledgerEntries;
      const slice = filtered.slice(offset, offset + limit);
      const nextOffset = offset + limit < filtered.length ? offset + limit : null;
      const ledger: RedactionLedger = { crew_locked: true, entries: slice, total: filtered.length, next_offset: nextOffset };
      return { status: 200, body: ledger };
    }
    if (head === "surfaces" && method === "PUT") {
      const change = body as { terminal?: boolean; agents?: boolean };
      terminal = change.terminal ?? terminal;
      agents = change.agents ?? agents;
      pushSettingsEntry("redaction.surface", "Redaction surface updated");
      return { status: 200, body: view() };
    }
    if (head === "formats" && method === "PUT" && id) {
      const format = FORMATS.find(([known]) => known === id);
      if (!format) return notFound("recognised format");
      const enabled = (body as { enabled: boolean }).enabled;
      if (enabled) formatsOff.delete(id); else formatsOff.add(id);
      pushSettingsEntry("redaction.format", `${format[1]} ${enabled ? "turned on" : "turned off"}`);
      return { status: 200, body: view() };
    }
    if (head === "projects" && method === "PUT" && id) {
      const project = projects().find((entry) => entry.id === id);
      if (!project) return notFound("project");
      const redaction = (body as { redaction: boolean }).redaction;
      if (redaction) off.delete(id); else off.add(id);
      pushSettingsEntry("redaction.project", `${project.name} redaction ${redaction ? "turned on" : "turned off"}`);
      return { status: 200, body: view() };
    }
    if (head === "patterns" && id === "test" && method === "POST") return { status: 200, body: test(body as RedactionPatternTestInput) };
    if (head === "patterns" && !id && method === "POST") return save(body as RedactionPatternInput, null);
    if (head === "patterns" && id && !extra && method === "GET") {
      const found = patterns.find((entry) => entry.id === id);
      return found ? { status: 200, body: { ...found } } : notFound("pattern");
    }
    if (head === "patterns" && id && !extra && method === "PUT") return save(body as RedactionPatternInput, id);
    if (head === "patterns" && id && method === "DELETE") {
      if (!patterns.some((entry) => entry.id === id)) return notFound("pattern");
      patterns = patterns.filter((entry) => entry.id !== id);
      return { status: 200, body: view() };
    }
    return { status: 404, body: { code: "not_found", message: `No mock for ${method} ${path}.` } };
  }

  return { reset, seedLedger, handle };
}
