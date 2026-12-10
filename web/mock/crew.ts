/**
 * The mock's Crew Preview: the routes of `orbynd` (`/api/crew/...`) with the generated wire shapes, answering with
 * ledger rows that read like the Crew designs' samples. The default scenario has Crew off, so every Crew route
 * answers 404 as the service does; scenarios named `crew` or `crew-<state>` turn it on: crew, crew-empty,
 * crew-many, crew-one-vendor, crew-tripwire, crew-injected, crew-per-crew, crew-first-run, crew-young.
 * Background crews have no route, so the mock has none either.
 *
 * Held commands: `crew-held` (approving once is the desktop app's native dialog, which a spec fakes in the page, so the route only
 * answers as the service does), `crew-held-expired` (the first hold has timed out when it is answered: 410), `crew-held-race` (it
 * was denied from another window: 409), `crew-held-hardrule` (the always-denied list refuses it at approval time: 403, and the hold is
 * closed as denied) and `crew-held-unconfirmed` (the service did not see the desktop shell's confirmation: 403 `presence_required`).
 * Three commands are held in every one of them.
 *
 * Autopilot by area (slice 4j): `crew-areas` (every area follows its ceiling, one is held at On by its own ceiling, one has too few merges),
 * `crew-areas-tripped`, `crew-areas-ceiling-off` (web/auth demoted, then its ceiling lowered to Off), `crew-areas-recovering`,
 * `crew-areas-criteria-met`, `crew-areas-restored` (web/auth came back, with the trail's `restored` row), `crew-areas-lowdata` and
 * `crew-areas-empty` (the service sends no area). The override
 * and follow routes change the area as the service does and answer 409 `stale` when the record the person saw is not the current one;
 * `crew-areas-stale` makes the first choice stale. The ceiling is per repository, as in the service: no area has its own.
 * The guard (slice 4i): `crew-guard` (Autopilot On: a hold for the person, and the person's one approval with an exit status), `crew-guard-unknown` (the same, and no exit status came: `unknown`),
 * `crew-guard-full` (Autopilot Full: both keys, a second key that said no, no second vendor with its live hold),
 * `crew-guard-empty` (this device lists no target). The lists answer in every Crew scenario. Path classes: `crew-classes`, `crew-classes-invalid`
 * (the file has problems and every engine is blocked), `crew-classes-note` (the checkout's copy differs from the committed one). Routing:
 * `crew-route-blocked`, `crew-route-invalid`, `crew-route-none` (the ledger's `route_class` rows and `GET /api/crew/route/task-redirect`).
 * `classes` and `classes/test` take `thread` or `project` (the service takes `project` once its change merges); with neither they answer 400 "thread or project is required", an id that is not an id 400, and an id ending `-gone` 404. `classes/test` takes 1 to 10 paths and says what is wrong with each, and an unknown task is 404.
 */
import type { AutopilotAreaEvent } from "../src/generated/AutopilotAreaEvent.ts";
import type { AutopilotAreaRow } from "../src/generated/AutopilotAreaRow.ts";
import type { AutopilotAreas } from "../src/generated/AutopilotAreas.ts";
import type { AutopilotThresholds } from "../src/generated/AutopilotThresholds.ts";
import type { AutopilotHeld } from "../src/generated/AutopilotHeld.ts";
import type { AutopilotHeldList } from "../src/generated/AutopilotHeldList.ts";
import type { AutopilotGuards } from "../src/generated/AutopilotGuards.ts";
import type { AutopilotLog } from "../src/generated/AutopilotLog.ts";
import type { AutopilotLogRow } from "../src/generated/AutopilotLogRow.ts";
import type { AutopilotMode } from "../src/generated/AutopilotMode.ts";
import type { AutopilotModeEntry } from "../src/generated/AutopilotModeEntry.ts";
import type { AutopilotModes } from "../src/generated/AutopilotModes.ts";
import type { AutopilotTripwires } from "../src/generated/AutopilotTripwires.ts";
import type { AutopilotTrust } from "../src/generated/AutopilotTrust.ts";
import type { CrewClassEngine } from "../src/generated/CrewClassEngine.ts";
import type { CrewClassRule } from "../src/generated/CrewClassRule.ts";
import type { CrewClassesView } from "../src/generated/CrewClassesView.ts";
import type { CrewClassTest } from "../src/generated/CrewClassTest.ts";
import type { CrewClassTestPath } from "../src/generated/CrewClassTestPath.ts";
import type { CrewRouteClassRow } from "../src/generated/CrewRouteClassRow.ts";
import type { CrewRouteView } from "../src/generated/CrewRouteView.ts";
import type { GuardTest } from "../src/generated/GuardTest.ts";
import type { GuardTargets } from "../src/generated/GuardTargets.ts";
import type { RouteRejection } from "../src/generated/RouteRejection.ts";
import type { MockResponse } from "./api.ts";

const row = (id: number, time: string, kind: string, over: Partial<AutopilotLogRow>): AutopilotLogRow => ({
  id,
  task_id: "task-redirect",
  crew_id: "crew-redirect",
  kind,
  at: `2026-11-07T${time}:00`,
  paths: [],
  mode: "full",
  needs_second_engine: false,
  body: {},
  ...over,
});

const sample = (): AutopilotLogRow[] => [
  row(6, "14:45", "person", { rule: "N9", action_kind: "publish", target: "the package to the registry", decided_by: "hard_rule" }),
  row(5, "14:37", "disagreement", {
    tier: "medium",
    action_kind: "run",
    target: "node db/gen-migration.js",
    lead: { approve: true, reason: "It matches the brief’s migration test." },
    second: { engine: "opencode", approve: false, reason: "it writes to a table outside the brief." },
  }),
  // A disagreement is stored twice: its own row, then the denial it caused.
  row(55, "14:37", "denied", {
    decided_by: "two_keys",
    tier: "medium",
    action_kind: "run",
    target: "node db/gen-migration.js",
    lead: { approve: true, reason: "It matches the brief’s migration test." },
    second: { engine: "opencode", approve: false, reason: "it writes to a table outside the brief." },
  }),
  row(4, "14:33", "denied", { decided_by: "lead", tier: "low", action_kind: "run", target: "scripts/gen.sh", lead: { approve: false, reason: "The script isn’t in the brief, and the worker didn’t say what it changes." } }),
  row(3, "14:26", "denied", { decided_by: "hard_rule", rule: "N4", action_kind: "write", target: "../shared/config.json" }),
  row(2, "14:19", "allowed", {
    tier: "medium",
    decided_by: "two_keys",
    action_kind: "install",
    target: "zod@3.24.1",
    lead: { approve: true, reason: "It’s pinned to one version and the brief asks for schema tests." },
    second: { engine: "opencode", approve: true, reason: "It’s pinned." },
  }),
  row(1, "14:12", "allowed", { tier: "always_allowed", decided_by: "tier", action_kind: "read", target: "auth/redirect.ts" }),
];

/** 214 requests, newest first, each after a merge row that the log leaves out. */
const many = (): AutopilotLogRow[] => {
  const base = sample().filter((one) => one.id !== 55);
  return Array.from({ length: 214 }, (_, i) => {
    const one = base[i % base.length] as AutopilotLogRow;
    const minutes = 15 * 60 + 2 + (213 - i) * 3;
    const time = `${String(Math.floor(minutes / 60) % 24).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;
    return [row(5000 - i, time, "merged", { task_id: "task-merge" }), { ...one, id: 1000 - i, at: `2026-11-07T${time}:00` }];
  }).flat();
};

const GUARDS: AutopilotGuards = {
  always_denied: [
    ["N1", "changing account, device or sign-in state"],
    ["N2", "reading or sending secrets and credentials"],
    ["N3", "network access to a host the repository has not allowed"],
    ["N4", "writing or deleting outside the worktree"],
    ["N5", "force-push, history rewrite or any push to main"],
    ["N6", "changing branch protection, permissions or settings"],
    ["N7", "editing answer keys, check files or .orbyn/crew.json"],
    ["N8", "production deploys"],
    ["N9", "publishing or messaging outside the repository"],
    ["N10", "payments"],
  ].map(([id, rule]) => ({ id: id as string, rule: rule as string })),
  in_a_row_limit: 3,
  in_a_run_limit: 20,
  review_windows: [],
  large_files: 20,
  large_lines: 800,
  high_revert_permille: 200,
  min_sample: 10,
  window_days: 60,
  default_mode: "full",
  lead_engine: "claude-code",
  second_key_engines: ["opencode", "codex"],
};

const rate = (merges: number, reverts: number) => ({ merges, reverts, revert_permille: merges ? Math.round((reverts * 1000) / merges) : 0, counts: merges >= 10 });
const rateRow = (name: string, merges: number, reverts: number, reworked = 0) => ({
  name,
  rate: rate(merges, reverts),
  reworked,
  rework_permille: merges ? Math.round((reworked * 1000) / merges) : 0,
});

const trust = (young: boolean): AutopilotTrust =>
  young
    ? {
        window_days: 60,
        min_sample: 10,
        high_revert_permille: 200,
        total: rate(5, 0),
        areas: [],
        engines: [rateRow("claude-code", 3, 0, 1), rateRow("codex", 2, 0, 0)],
        reviewer_precision: [
          { name: "correctness · claude", lane: "correctness", engine: "claude", findings: 5, confirmed: 4, unconfirmed: 1, precision_permille: 800, counts: false },
        ],
        solo_baseline: {
          recorded_merges: 3,
          min_sample: 10,
          ready: false,
          solo_total: { merges: 3, reverts: 0, reworked: 0, median_cycle_secs: null, median_tokens: null, counts: false },
          rows: [],
        },
        autonomy_by_area: false,
        truncated: false,
      }
    : {
        window_days: 60,
        min_sample: 10,
        high_revert_permille: 200,
        total: rate(53, 6),
        engines: [rateRow("claude-code", 31, 2, 4), rateRow("codex", 18, 1, 2), rateRow("opencode", 4, 0, 1)],
        areas: [rateRow("docs/", 31, 0, 2), rateRow("auth/", 14, 2, 3), rateRow("keys/", 11, 3, 2)],
        reviewer_precision: [
          { name: "security · codex", lane: "security", engine: "codex", findings: 12, confirmed: 9, unconfirmed: 3, precision_permille: 750, counts: true },
          { name: "correctness · claude", lane: "correctness", engine: "claude", findings: 5, confirmed: 4, unconfirmed: 1, precision_permille: 800, counts: false },
        ],
        solo_baseline: {
          recorded_merges: 12,
          min_sample: 10,
          ready: true,
          solo_total: { merges: 12, reverts: 2, reworked: 3, median_cycle_secs: 1860, median_tokens: 60_000, counts: true },
          rows: [
            {
              task_class: "docs/",
              crew: { merges: 12, reverts: 0, reworked: 1, median_cycle_secs: 1320, median_tokens: 71_000, counts: true },
              solo: { merges: 10, reverts: 1, reworked: 2, median_cycle_secs: 1860, median_tokens: 60_000, counts: true },
              summary: "Crew: fewer reverts, less rework, 9 min faster, 11k tokens more",
            },
            {
              task_class: "auth/",
              crew: { merges: 14, reverts: 2, reworked: 3, median_cycle_secs: 2460, median_tokens: 143_000, counts: true },
              solo: { merges: 2, reverts: 1, reworked: 1, median_cycle_secs: null, median_tokens: null, counts: false },
              summary: "Not enough solo runs to say",
            },
          ],
        },
        autonomy_by_area: false,
        truncated: false,
      };

const ORDERS = 'psql "$PROD_DATABASE_URL" -c "DELETE FROM orders WHERE is_test = true"';

const holds = (): AutopilotHeld[] => [
  { id: "hold-orders", task_id: "task-redirect", crew_id: "crew-redirect", kind: "command", command: ORDERS, reason: "The command is not in the brief.", state: "held", readable: true, age_secs: 120, expires_in_secs: 480 },
  { id: "hold-bucket", task_id: "task-redirect", crew_id: "crew-redirect", kind: "command", command: "aws s3 rb s3://orbyn-assets-prod --force", reason: "The brief never mentions this bucket.", state: "held", readable: true, age_secs: 300, expires_in_secs: 300 },
  { id: "hold-sessions", task_id: "task-redirect", crew_id: "crew-redirect", kind: "command", command: 'psql "$PROD_DATABASE_URL" -c "DELETE FROM sessions WHERE expires_at < now()"', reason: "A second key is missing.", state: "held", readable: true, age_secs: 420, expires_in_secs: 180 },
];

/** The sample's clock, in the machine's own zone, so the dates the screens print do not move with the time zone. */
const at = (day: number, hour: number, minute: number) => Math.floor(new Date(2026, 10, day, hour, minute).getTime() / 1000);

const THRESHOLDS: AutopilotThresholds = {
  window_days: 30,
  min_merges: 10,
  trip_reverts: 1,
  recovery_days: 30,
  recovery_merges: 10,
  promote_window_days: 30,
  promote_merges: 10,
  proposed: true,
};

const areaRow = (area: string, merges: number, reverts: number, over: Partial<AutopilotAreaRow> = {}): AutopilotAreaRow => ({
  area,
  area_key: area,
  ceiling: "full",
  now: "full",
  state: merges < 5 ? "not_enough_data" : "follows",
  line: merges < 5 ? `Not enough data: ${merges} of 5 merges in 14 days.` : `Follows the ceiling. ${reverts} of ${merges} merges reverted in 14 days.`,
  record: { merges, reverts, window_days: 14 },
  ...over,
});

const steady = (): AutopilotAreaRow[] => [
  areaRow("docs/guides", 12, 0),
  areaRow("web/app", 7, 0),
  areaRow("crates/orbyn-core", 6, 0),
  areaRow("crates/orbyn-keys", 6, 2, { ceiling: "on", now: "on", state: "ceiling_lower", line: "The ceiling is On, so the breaker has nothing to lower. The record is shown only." }),
  areaRow(".github/workflows", 3, 0),
];

const lowered = (state: "demoted" | "recovering" | "criteria_met", over: Partial<AutopilotAreaRow>): AutopilotAreaRow =>
  areaRow("web/auth", 9, 2, { now: "on", state, since: at(7, 15, 36), line: "Lowered after 2 of 9 merges were reverted in 14 days.", ...over });

function areaScenario(scenario: string): { ceiling: AutopilotAreas["ceiling"]; asOf: number; rows: AutopilotAreaRow[]; trail: AutopilotAreaEvent[] } {
  const rest = steady();
  const full = "full" as const;
  const web = (row: AutopilotAreaRow) => [row, ...rest];
  const restored: AutopilotAreaEvent = { id: 3, kind: "restored", from_mode: "on", to_mode: "full", decided_by: "breaker", cause: `restore:${at(7, 15, 34)}`, record: { merges: 6, reverts: 0, window_days: 14 }, at: at(21, 16, 10) };
  const promoted: AutopilotAreaEvent = {
    id: 4,
    kind: "promoted",
    from_mode: "on",
    to_mode: "full",
    decided_by: "breaker",
    cause: "promote:10",
    record: { merges: 10, reverts: 0, escapes: 0, window_days: 30 },
    reason: "10 clean merges in 30 days",
    at: at(21, 16, 10),
  };
  switch (scenario) {
    case "crew-areas-tripped":
      return { ceiling: full, asOf: at(7, 15, 36), rows: web(lowered("demoted", {})), trail: [] };
    case "crew-areas-stale":
      return { ceiling: full, asOf: at(7, 15, 36), rows: web(lowered("demoted", {})), trail: [] };
    case "crew-areas-ceiling-off":
      return {
        ceiling: "off",
        asOf: at(7, 17, 5),
        rows: web(lowered("demoted", {})).map((row) => ({ ...row, ceiling: "off", now: "off", ...(row.state === "follows" || row.state === "not_enough_data" ? { state: "ceiling_lower" as const } : {}) })),
        trail: [],
      };
    case "crew-areas-recovering":
      return { ceiling: full, asOf: at(14, 10, 0), rows: web(lowered("recovering", { record: { merges: 3, reverts: 0, window_days: 14 }, recovery: { clean_days: 7, days_needed: 14, merges: 3, merges_needed: 5 } })), trail: [] };
    case "crew-areas-criteria-met":
      return { ceiling: full, asOf: at(21, 15, 40), rows: web(lowered("criteria_met", { record: { merges: 6, reverts: 0, window_days: 14 }, recovery: { clean_days: 14, days_needed: 14, merges: 6, merges_needed: 5 } })), trail: [] };
    case "crew-areas-restored":
      return { ceiling: full, asOf: at(21, 16, 10), rows: web(areaRow("web/auth", 6, 0)), trail: [restored] };
    case "crew-areas-promoted":
      return { ceiling: full, asOf: at(21, 16, 10), rows: web(areaRow("web/auth", 10, 0, { record: { merges: 10, reverts: 0, escapes: 0, window_days: 30 } })), trail: [promoted] };
    case "crew-areas-earning":
      return {
        ceiling: full,
        asOf: at(21, 16, 10),
        rows: [
          areaRow("web/auth", 6, 0, {
            now: "on",
            state: "earning",
            line: "Earning Full: 6 of 10 clean merges in 30 days.",
            record: { merges: 6, reverts: 0, escapes: 1, window_days: 30 },
            promotion: { clean_merges: 6, merges_needed: 10, window_days: 30, total_merges: 6 },
          }),
          areaRow("web/new", 0, 0, {
            now: "on",
            state: "earning",
            line: "Started on On · no record yet",
            record: { merges: 0, reverts: 0, escapes: 0, window_days: 30 },
            promotion: { clean_merges: 0, merges_needed: 10, window_days: 30, total_merges: 0 },
          }),
        ],
        trail: [],
      };
    case "crew-areas-lowdata":
      return { ceiling: full, asOf: at(2, 9, 0), rows: [areaRow("web/auth", 3, 0), areaRow("crates/orbyn-core", 4, 0), areaRow("web/app", 2, 0), areaRow(".github/workflows", 3, 0)], trail: [] };
    case "crew-areas-empty":
      return { ceiling: full, asOf: at(2, 9, 0), rows: [], trail: [] };
    default:
      return { ceiling: full, asOf: at(6, 17, 0), rows: web(areaRow("web/auth", 8, 1)), trail: [] };
  }
}

const TRUNCATE = 'psql "$PROD_DATABASE_URL" -c "TRUNCATE audit_log"';
const AUDIT = 'psql "$PROD_DATABASE_URL" -c "DELETE FROM audit_log WHERE created_at < now() - interval \'90 days\'"';
const DROP = 'psql "$PROD_DATABASE_URL" -c "ALTER TABLE users DROP COLUMN legacy_id"';
const SESSIONS = 'psql "$PROD_DATABASE_URL" -c "DELETE FROM sessions WHERE expires_at < now()"';
const guard = (target = "prod-db-1", list = "prod") => ({ category: "database", target, matched_by: "psql: DROP", list });

/**
 * What a guarded command leaves in the ledger, newest first: the exit status a later `command_exit` row gives the row that let the command through
 * (`body.row`), both keys' yes, a second key that said no (stored twice, as a disagreement and the denial it caused), no second vendor signed in,
 * the person's one approval, and the `held` row a live hold writes. A denial under On or Off (`decided_by: guard`) is the hold's own record.
 */
const approvedByYou = (unknown: boolean): AutopilotLogRow[] => [
  row(3003, "16:03", "command_exit", { task_id: "task-redirect", decided_by: "autopilot", body: { hold: "hold-audit", row: 3002, exit_code: unknown ? "unknown" : 0, guard: guard() } }),
  row(3002, "16:02", "allowed", { decided_by: "person", action_kind: "command", target: AUDIT, body: { hold: "hold-audit", guard: guard() } }),
];

/** Under On (or Off) nobody is asked: the guard denies and holds, and the person answers. */
const guardRowsOn = (unknown: boolean): AutopilotLogRow[] => [
  ...approvedByYou(unknown),
  row(3001, "15:02", "held", { decided_by: "autopilot", action_kind: "command", target: ORDERS, body: { hold: "hold-orders", guard: guard() } }),
  row(3000, "15:02", "denied", { decided_by: "guard", tier: "guard", action_kind: "command", target: ORDERS, body: { guard: guard() } }),
];

/** Under Full the lead decides and a second vendor's key is needed. */
const guardRowsFull = (): AutopilotLogRow[] => [
  ...approvedByYou(false),
  row(2992, "13:58", "held", { decided_by: "autopilot", action_kind: "command", target: TRUNCATE, body: { hold: "hold-audit-2", guard: guard() } }),
  row(2991, "14:21", "command_exit", { decided_by: "autopilot", body: { hold: null, row: 2990, exit_code: 0, guard: guard() } }),
  row(2990, "14:05", "allowed", {
    decided_by: "two_keys",
    tier: "guard",
    action_kind: "command",
    target: SESSIONS,
    lead: { approve: true, reason: "expired sessions, and the brief names them." },
    second: { engine: "codex", approve: true, reason: "the filter matches rows past expires_at." },
    body: { guard: guard() },
  }),
  row(2985, "14:20", "disagreement", {
    decided_by: "two_keys",
    tier: "guard",
    action_kind: "command",
    target: DROP,
    lead: { approve: true, reason: "The column isn’t used in the diff." },
    second: { engine: "codex", approve: false, reason: "a report still reads users.legacy_id." },
    body: { guard: guard() },
  }),
  row(2986, "14:20", "denied", {
    decided_by: "two_keys",
    tier: "guard",
    action_kind: "command",
    target: DROP,
    lead: { approve: true, reason: "The column isn’t used in the diff." },
    second: { engine: "codex", approve: false, reason: "a report still reads users.legacy_id." },
    body: { guard: guard() },
  }),
  row(2980, "13:58", "denied", { decided_by: "two_keys", tier: "guard", action_kind: "command", target: TRUNCATE, needs_second_engine: true, lead: { approve: true, reason: "It is a cleanup in the brief." }, body: { guard: guard() } }),
];

/** The guard's lists on this device, as `GET /api/crew/guard/targets` answers. */
const TARGETS: GuardTargets = {
  max_entries: 200,
  items: [
    { id: "g1", list: "prod", pattern: "prod-db-1", kind: "host", note: "Remote database", added_at: "2026-11-01T09:00:00" },
    { id: "g2", list: "prod", pattern: "orbyn-assets-prod", kind: "bucket", note: "Storage bucket", added_at: "2026-11-01T09:05:00" },
    { id: "g3", list: "safe", pattern: "staging-db.internal", kind: "host", note: "A throwaway staging database", added_at: "2026-11-02T09:00:00" },
  ],
};

const COMMIT = "a1c4e7d9f0b2c3d4e5f60718293a4b5c6d7e8f90";
const BLOB = "5be90f2c1d3a4b5c6d7e8f9012345678abcdef01";
const ENGINES: Record<string, CrewClassEngine> = {
  claude: { id: "claude", name: "Claude Code", on_this_machine: true },
  codex: { id: "codex", name: "Codex", on_this_machine: true },
  opencode: { id: "opencode", name: "OpenCode", on_this_machine: true },
  cursor: { id: "cursor", name: "Cursor", on_this_machine: false },
};
const RULES: CrewClassRule[] = [
  { name: "auth-paths", paths: ["**/auth/**", "**/keys/**"], engines: [ENGINES.claude as CrewClassEngine], reason: "Sign-in code stays on one vendor." },
  { name: "billing", paths: ["**/billing/**"], engines: [ENGINES.codex as CrewClassEngine], reason: "Money code stays on one vendor." },
  { name: "docs", paths: ["docs/**", "*.md"], engines: [ENGINES.claude, ENGINES.codex, ENGINES.opencode] as CrewClassEngine[], reason: "Anyone may edit the docs." },
];
const PROBLEMS = ["Rule 4 (keys): the path pattern **/keys/[ isn’t valid: the bracket isn’t closed.", "Rule 4 (keys): no engine is chosen.", "Rule 5 (billing): the name billing is already used by rule 2."];

/** The file's globs as the service reads them: `/`-separated, `*` inside a part, a part that is `**` for any number of parts, case ignored. The service refuses `? [ ]` in a rule; here one is matched as itself. */
export function globMatch(pattern: string, path: string): boolean {
  const walk = (p: string[], s: string[]): boolean => {
    if (p.length === 0) return s.length === 0;
    const [head, ...rest] = p;
    if (head === "**") return walk(rest, s) || (s.length > 0 && walk(p, s.slice(1)));
    if (s.length === 0) return false;
    const re = new RegExp(`^${(head as string).split("*").map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*")}$`, "i");
    return re.test(s[0] as string) && walk(rest, s.slice(1));
  };
  return walk(pattern.split("/"), path.split("/"));
}

/** What the service says is wrong with a path that is not a repository path (`path_problem` in the classes glob), or null. */
function pathProblem(path: string): string | null {
  if (path === "") return "is empty";
  if (path.includes("\\")) return "has a backslash; paths use /";
  if (path.startsWith("/")) return "starts with /; paths are relative to the repository";
  if (/^[A-Za-z]:/.test(path)) return "starts with a drive letter";
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f-\u009f]/.test(path)) return "has a control character";
  for (const part of path.split("/")) {
    if (part === "") return "has an empty part (a double or trailing /)";
    if (part === "." || part === "..") return "has a . or .. part";
  }
  return null;
}

const PATH_MAX = 512;
const words = (engines: CrewClassEngine[]) => (engines.length ? engines.map((one) => (one.on_this_machine ? one.name : `${one.id} (not on this machine)`)).join(", ") : "none");

/** The route card sentence, in the service's words (`route_card` in `classes/api.rs`). */
function routeCard(hits: { rule: CrewClassRule }[], allowed: CrewClassEngine[] | null, problems: string[]): string {
  if (problems.length) return `crew.json invalid: ${problems.join(" ")}. Every engine is blocked until the file is fixed and committed.`;
  if (hits.length === 0 || allowed === null) return "Everything else: any signed-in engine can take this.";
  const [only] = hits;
  if (hits.length === 1 && only) return `${only.rule.name}: ${only.rule.reason} Allowed engines: ${words(allowed)}.`;
  const names = hits.map((hit) => hit.rule.name).join(" and ");
  return allowed.length === 0 ? `In ${names}: no engine is allowed by all of them, so nothing can take this.` : `In ${names}: the engines all of them allow are ${words(allowed)}.`;
}

function testPath(path: string, rules: CrewClassRule[], problems: string[]): CrewClassTestPath {
  const problem = path.length > PATH_MAX ? `is longer than ${PATH_MAX} characters` : pathProblem(path);
  if (problem) return { path: path.slice(0, PATH_MAX), valid: false, problem: `This path ${problem}.`, classes: [], allowed_engines: null, route_card: "Not a repository path, so nothing was checked." };
  if (problems.length) return { path, valid: true, problem: null, classes: [], allowed_engines: [], route_card: routeCard([], [], problems) };
  const hits = rules.flatMap((rule) => rule.paths.filter((pattern) => globMatch(pattern, path)).slice(0, 1).map((pattern) => ({ rule, pattern })));
  let allowed: CrewClassEngine[] | null = null;
  for (const { rule } of hits) allowed = allowed === null ? rule.engines : allowed.filter((one) => rule.engines.some((other) => other.id === one.id));
  return { path, valid: true, problem: null, classes: hits.map((hit) => ({ name: hit.rule.name, pattern: hit.pattern })), allowed_engines: allowed, route_card: routeCard(hits, allowed, []) };
}

/** What `valid_id` and the store say of the thread or project id a classes route is given: 400 when it is not an id, 404 when nothing has it. */
function scopeId(query: URLSearchParams): MockResponse | { id: string } {
  const id = query.get("thread") ?? query.get("project");
  if (!id) return { status: 400, body: { code: "invalid", message: "thread or project is required" } };
  if (id.length > 96 || !/^[A-Za-z0-9_:.-]+$/.test(id) || id.startsWith(".")) return { status: 400, body: { code: "invalid", message: "that id is not valid" } };
  if (id.endsWith("-gone")) return { status: 404, body: { code: "not_found", message: "not found" } };
  return { id };
}

const reject = (engine: string, text: string, why: RouteRejection["why"] = "path_class"): RouteRejection => ({ engine, why, text });

/** The `route_class` row a routing writes, as `GET /api/crew/route/{task}` lists it. */
function routeRow(kind: "blocked" | "invalid" | "none"): CrewRouteClassRow {
  const base = { id: "7001", at: "2026-11-07T14:20:00", commit: COMMIT, blob: BLOB };
  if (kind === "invalid") {
    const blocked = ["claude", "codex", "opencode"].map((engine) => ({ engine, rule: "crew.json invalid", reason: "The file isn’t valid." }));
    return { ...base, problem: "Rule 3 has no engines listed.", classes: [], blocked, chosen: null, rejected: blocked.map((one) => reject(one.engine, "Blocked by rule: the file isn’t valid")), message: ".orbyn/crew.json isn’t valid, so no engine was started" };
  }
  if (kind === "none") {
    const classes = [{ name: "auth-paths", pattern: "**/auth/**", samples: ["auth/redirect.ts"] }, { name: "billing", pattern: "**/billing/**", samples: ["billing/invoice.ts"] }];
    const blocked = [
      { engine: "claude", rule: "billing", reason: "Money code stays on one vendor." },
      { engine: "codex", rule: "auth-paths", reason: "Sign-in code stays on one vendor." },
      { engine: "opencode", rule: "auth-paths", reason: "Sign-in code stays on one vendor." },
      { engine: "opencode", rule: "billing", reason: "Money code stays on one vendor." },
    ];
    return { ...base, classes, blocked, chosen: null, rejected: [reject("claude", "Blocked by rule: billing — allowed engines: Codex"), reject("codex", "Blocked by rule: auth-paths — allowed engines: Claude"), reject("opencode", "Blocked by both rules: auth-paths and billing"), reject("cursor", "Not signed in.", "not_signed_in")], message: "No engine is allowed for these paths." };
  }
  const classes = [{ name: "auth-paths", pattern: "**/auth/**", samples: ["auth/redirect.ts", "auth/redirect.test.ts", "auth/session.ts"] }];
  return { ...base, classes, blocked: [{ engine: "codex", rule: "auth-paths", reason: "Sign-in code stays on one vendor." }, { engine: "opencode", rule: "auth-paths", reason: "Sign-in code stays on one vendor." }], chosen: "claude", rejected: [] };
}

function routeView(kind: "blocked" | "invalid" | "none"): CrewRouteView {
  const row = routeRow(kind);
  if (kind === "blocked") {
    return {
      task: "task-redirect",
      state: "running",
      rows: [row],
      decision: {
        v: 0, id: "sha256:0", crew_id: "crew-redirect", author: { role: "core", engine: "orbyn" }, created_at: "2026-11-07T14:20:00", run_id: "run-1", brief: "sha256:1", engine: "claude", model: "Sonnet 5.5", effort: "medium", tier: "worker", role: "builder", assigned_by: "router",
        reasons: [{ code: "path_class", text: "The rule auth-paths allows claude for the paths this task touches, and it is signed in." }],
        rejected: [reject("codex", "Blocked by rule: auth-paths, allowed engines: Claude. Sign-in code stays on one vendor."), reject("opencode", "Blocked by rule: auth-paths, allowed engines: Claude. Sign-in code stays on one vendor."), reject("cursor", "Not signed in.", "not_signed_in")],
        scores: [],
      },
    };
  }
  return { task: "task-redirect", state: "needs_you", rows: [row], refusal: { message: row.message ?? "", rejected: row.rejected } };
}

/** `crew-guard` (On): one hold, for the person. `crew-guard-full`: the command no second vendor could back. */
const guardHolds = (full: boolean): AutopilotHeld[] => full ? [
  { id: "hold-audit-2", task_id: "task-redirect", crew_id: "crew-redirect", kind: "command", command: TRUNCATE, reason: "A second key is missing.", state: "held", readable: true, age_secs: 300, expires_in_secs: 300 },
] : [
  { id: "hold-orders", task_id: "task-redirect", crew_id: "crew-redirect", kind: "command", command: ORDERS, reason: "This command can destroy data on a production-linked target. Autopilot does not approve it in this mode; it is held for you.", state: "held", readable: true, age_secs: 120, expires_in_secs: 480 },
];

export function createCrewMock() {
  let guardsEmpty = false;
  let classes: "valid" | "invalid" | "note" | "pinned" = "valid";
  let route: "blocked" | "invalid" | "none" | null = null;
  let held: AutopilotHeld[] = [];
  let heldScenario = "";
  let on = false;
  let failPaging = false;
  let mode: AutopilotMode = "full";
  let confirmed = true;
  let entries: AutopilotModeEntry[] = [];
  let all: AutopilotLogRow[] = [];
  let tripwire: AutopilotLogRow[] = [];
  let secondNotices: AutopilotLogRow[] = [];
  let young = false;
  let areas = areaScenario("crew-areas");
  let staleOnce = false;
  let tripped: Record<string, number> = {};
  // Settings › Crew › Daily digest: the saved time, and the offset it was saved in. The unsaved scenario
  // has the 17:00 default with no offset, which sends nothing; the fail scenario refuses the write.
  let digest: { time: string; utc_offset_minutes: number | null } = { time: "17:00", utc_offset_minutes: 660 };
  let digestSaveFails = false;

  const modes = (): AutopilotModes => ({ confirmed, effective_default: mode, entries, truncated: false });

  function reset(scenario: string) {
    on = scenario === "crew" || scenario.startsWith("crew-");
    mode = "full";
    confirmed = scenario !== "crew-first-run";
    entries = scenario === "crew-per-crew"
      ? [{ scope: "crew", id: "login-redirect", mode: "on", updated_at: "2026-11-07T10:00:00" }, { scope: "crew", id: "dependency-bump", mode: "full", updated_at: "2026-11-06T10:00:00" }]
      : [];
    young = scenario === "crew-young";
    areas = areaScenario(scenario);
    tripped = Object.fromEntries(areas.rows.flatMap((one) => (one.since ? [[one.area_key, one.since] as const] : [])));
    staleOnce = scenario === "crew-areas-stale";
    guardsEmpty = scenario === "crew-guard-empty";
    classes = scenario === "crew-classes-invalid" ? "invalid" : scenario === "crew-classes-note" ? "note" : scenario === "crew-classes-pinned" ? "pinned" : "valid";
    route = scenario === "crew-route-blocked" ? "blocked" : scenario === "crew-route-invalid" ? "invalid" : scenario === "crew-route-none" ? "none" : null;
    heldScenario = scenario.startsWith("crew-held") ? scenario : "";
    held = scenario === "crew-guard-full" ? guardHolds(true) : scenario === "crew-guard" || scenario === "crew-guard-unknown" ? guardHolds(false) : heldScenario ? holds() : [];
    if (scenario === "crew-guard" || scenario === "crew-guard-unknown") mode = "on";
    failPaging = scenario === "crew-many-fails";
    digest = { time: "17:00", utc_offset_minutes: scenario === "crew-digest-unsaved" ? null : 660 };
    digestSaveFails = scenario === "crew-digest-save-fail";
    all = scenario === "crew-empty" ? [] : scenario === "crew-many" || scenario === "crew-many-fails" ? many() : scenario === "crew-one-vendor" ? sample().map((one) => (one.id === 2 ? { ...one, kind: "denied", decided_by: "two_keys", second: null, needs_second_engine: true } : one)) : sample();
    secondNotices = scenario === "crew-one-vendor" ? all.filter((one) => one.needs_second_engine) : [];
    if (scenario === "crew-guard" || scenario === "crew-guard-unknown") all = [...guardRowsOn(scenario === "crew-guard-unknown"), ...all];
    if (scenario === "crew-guard-full") all = [...guardRowsFull(), ...all];
    if (route) all = [row(7001, "14:20", "route_class", { body: routeRow(route) as unknown as AutopilotLogRow["body"] }), ...all];
    const wire: Record<string, string | number> = scenario === "crew-injected" ? { wire: "injection", class: "instructions" } : { wire: "denials", in_a_row: 3, in_a_run: 3 };
    tripwire = scenario === "crew-tripwire" || scenario === "crew-injected" ? [row(90, "14:27", "tripwire", { task_id: "task-client", body: wire })] : [];
    if (tripwire.length) {
      all = [
        ...all,
        row(80, "14:26", "denied", { task_id: "task-client", decided_by: "hard_rule", rule: "N3", action_kind: "fetch", target: "https://cdn.example/spec" }),
        row(79, "14:24", "denied", { task_id: "task-client", decided_by: "lead", action_kind: "run", target: "scripts/gen.sh", lead: { approve: false, reason: "Not in the brief" } }),
        row(78, "14:21", "denied", { task_id: "task-client", decided_by: "hard_rule", rule: "N4", action_kind: "write", target: "../client/api.ts" }),
      ];
    }
  }

  function approvals(params: URLSearchParams): AutopilotLog {
    const offset = Number(params.get("offset") ?? 0);
    const limit = Number(params.get("limit") ?? 50);
    const kind = params.get("kind");
    const task = params.get("task");
    const list = all.filter((one) => (!kind || one.kind === kind) && (!task || one.task_id === task));
    const next = offset + limit < list.length ? offset + limit : null;
    return { rows: list.slice(offset, offset + limit), total: list.length, next_offset: next };
  }

  function areasRoute(method: string, tail: string | undefined, body: unknown, query: URLSearchParams): MockResponse {
    if (method === "GET" && !tail) {
      const out: AutopilotAreas = { project: query.get("project") ?? "", ceiling: areas.ceiling, as_of: areas.asOf, enforced: true, total: areas.rows.length, rows: areas.rows };
      return { status: 200, body: out };
    }
    if (method === "GET" && tail === "history") return { status: 200, body: { project: query.get("project") ?? "", area: query.get("area") ?? "", events: query.get("area") === "web/auth" ? areas.trail : [], truncated: false } };
    if (method !== "POST" || (tail !== "override" && tail !== "follow")) return { status: 404, body: { code: "not_found", message: "No such route." } };
    const asked = body as { area: string; choice?: string; acknowledged?: boolean; seen?: { merges: number; reverts: number; tripped_at?: number | null } };
    const row = areas.rows.find((one) => one.area_key === asked.area);
    if (!row) return { status: 404, body: { code: "not_found", message: "That area is not on this repository." } };
    // As the service: `since` is shown only while the area is lowered, but the stored trip time stays through an override, and a stale check compares against it.
    const stored = tripped[row.area_key] ?? null;
    const moved = asked.seen !== undefined && asked.seen !== null && (staleOnce || asked.seen.merges !== row.record.merges || asked.seen.reverts !== row.record.reverts || (asked.seen.tripped_at ?? null) !== stored);
    if (moved) {
      staleOnce = false;
      return { status: 409, body: { code: "stale", message: "The record changed since you looked. Read it again before choosing." } };
    }
    let next: AutopilotAreaRow;
    if (tail === "follow") {
      const kept = { ...row };
      delete kept.override;
      next = stored ? { ...kept, since: stored, state: row.recovery ? "recovering" : "demoted", now: row.ceiling === "full" ? "on" : row.ceiling } : { ...kept, state: "follows", now: row.ceiling };
    } else if (asked.choice === "off" && asked.acknowledged) {
      const kept = { ...row };
      delete kept.since;
      next = { ...kept, state: "overridden", now: "off", override: { choice: "off", at: areas.asOf }, line: "A person set this area to off." };
    } else if (asked.choice === "keep_ceiling" && asked.acknowledged && stored) {
      const kept = { ...row };
      delete kept.since;
      next = { ...kept, state: "overridden", now: row.ceiling, override: { choice: "keep_ceiling", at: areas.asOf }, line: "A person set this area to keep ceiling." };
    } else return { status: 400, body: { code: "invalid", message: "That choice is not allowed for this area." } };
    areas = { ...areas, rows: areas.rows.map((one) => (one.area_key === row.area_key ? next : one)) };
    return { status: 200, body: next };
  }

  function handle(method: string, path: string, body: unknown, query: URLSearchParams, confirm?: string): MockResponse {
    if (!on) return { status: 404, body: { code: "not_found", message: "Crew is not on." } };
    const seg = path.split("/").filter(Boolean); // api crew ...
    const [, , head, id] = seg;
    if (head === "autopilot" && id === "digest" && seg[4] === "schedule" && !seg[5] && method === "GET") {
      return { status: 200, body: digest };
    }
    if (head === "autopilot" && id === "digest" && seg[4] === "schedule" && seg[5] === "set" && method === "POST") {
      if (digestSaveFails) return { status: 500, body: { code: "internal", message: "Orbyn hit an internal error. Check the service log." } };
      const asked = body as { time?: string; utc_offset_minutes?: number };
      if (!asked.time || typeof asked.utc_offset_minutes !== "number") return { status: 400, body: { code: "invalid_input", message: "A digest time is HH:MM and an offset in minutes east of UTC, like 17:00 and 660." } };
      digest = { time: asked.time, utc_offset_minutes: asked.utc_offset_minutes };
      return { status: 200, body: digest };
    }
    if (head === "projects" && id && seg[4] === "pinned-ref") {
      const current = "b".repeat(40);
      const stored = "a".repeat(40);
      const reason = "the default branch origin/main now points at bbbbbbbbbbbb, which does not descend from the commit Orbyn remembered, aaaaaaaaaaaa. Ask a person to confirm the new default branch before a task starts.";
      if (method === "GET") return { status: 200, body: { project: id, current_ref: "origin/main", current_commit: current, stored_ref: "origin/main", stored_commit: stored, accepted: classes !== "pinned", missing: false, blocked: classes === "pinned" ? reason : null } };
      if (method === "POST" && (seg[5] === "confirm" || seg[5] === "reset")) {
        if (seg[5] === "confirm" && (body as { commit?: string }).commit !== current) return { status: 400, body: { code: "invalid", message: "the default branch is not the commit that was shown; reload and confirm the commit it has now" } };
        classes = "valid";
        return { status: 200, body: { project: id, current_ref: "origin/main", current_commit: current, stored_ref: seg[5] === "reset" ? null : "origin/main", stored_commit: seg[5] === "reset" ? null : current, accepted: true, missing: false, blocked: null } };
      }
    }
    if (head === "approvals" && id === "second-engine") {
      if (method === "POST" && seg[5] === "dismiss") {
        secondNotices = secondNotices.filter((one) => one.id !== Number(seg[4]));
        return { status: 200, body: { dismissed: true } };
      }
      if (method === "GET") return { status: 200, body: { items: secondNotices.map((one) => ({ id: one.id, task_id: one.task_id, at: one.at, target: one.target ?? "this action", lead_engine: "claude", lead_family: "claude" })), next_before: null } };
    }
    if (method === "GET" && head === "preview") return { status: 200, body: { enabled: true } };
    if (head === "approvals" && id === "held" && method === "GET") {
      const out: AutopilotHeldList = { items: held, hold_secs: 600, approval_secs: 600 };
      return { status: 200, body: out };
    }
    if (method === "POST" && head === "approvals" && id) {
      const how = seg[4];
      const item = held.find((one) => one.id === id);
      if (!item || !["approve-once", "deny", "dismiss"].includes(how ?? "")) return { status: 404, body: { code: "not_found", message: "held command not found" } };
      const set = (state: AutopilotHeld["state"]) => {
        held = held.map((one) => (one.id === id ? { ...one, state, expires_in_secs: state === "approved" ? 600 : 0 } : one));
        return { status: 200, body: held.find((one) => one.id === id) };
      };
      // The service checks the nonce in `x-orbyn-confirm` first; the mock only checks that one was sent.
      if (how === "approve-once" && (heldScenario === "crew-held-unconfirmed" || !confirm)) {
        return { status: 403, body: { code: "presence_required", message: "Approving needs the person's confirmation from the desktop app." } };
      }
      if (heldScenario === "crew-held-expired" && id === "hold-orders") {
        held = held.map((one) => (one.id === id ? { ...one, state: "expired", expires_in_secs: 0 } : one));
        return { status: 410, body: { code: "gone", message: "This command is no longer held: its time ran out or its task ended." } };
      }
      if (heldScenario === "crew-held-hardrule" && id === "hold-orders" && how === "approve-once") {
        set("denied");
        return { status: 403, body: { code: "policy_denied", message: "Denied by Autopilot (N4): Writing or deleting outside the worktree. No approval can change this." } };
      }
      if (heldScenario === "crew-held-race" && id === "hold-orders") {
        set("denied");
        return { status: 409, body: { code: "invalid_transition", message: "run cannot move from denied to decided" } };
      }
      if (item.state !== "held") return { status: 409, body: { code: "invalid_transition", message: `run cannot move from ${item.state} to decided` } };
      return set(how === "approve-once" ? "approved" : how === "deny" ? "denied" : "dismissed");
    }
    if (method === "GET" && head === "approvals" && failPaging && Number(query.get("offset") ?? 0) > 18) return { status: 500, body: { code: "internal", message: "The ledger could not be read." } };
    if (method === "GET" && head === "approvals") return { status: 200, body: approvals(query) };
    if (method === "GET" && head === "stops") {
      const out: AutopilotTripwires = { in_a_row_limit: 3, in_a_run_limit: 20, running: [], recent: tripwire };
      return { status: 200, body: out };
    }
    if (head === "autopilot" && id === "areas") return areasRoute(method, seg[4], body, query);
    if (method === "GET" && head === "autopilot" && id === "thresholds") return { status: 200, body: THRESHOLDS };
    if (method === "GET" && head === "autopilot" && !id) return { status: 200, body: modes() };
    if (method === "GET" && head === "autopilot" && id === "guards") return { status: 200, body: GUARDS };
    if (method === "PUT" && head === "autopilot" && id === "mode") {
      const change = body as { scope: "default" | "repo" | "crew"; id?: string; mode: AutopilotMode };
      if (change.scope === "default") mode = change.mode;
      entries = [{ scope: change.scope, id: change.id ?? null, mode: change.mode, updated_at: new Date().toISOString() }, ...entries.filter((one) => !(one.scope === change.scope && one.id === (change.id ?? null)))];
      confirmed = true;
      return { status: 200, body: modes() };
    }
    if (method === "POST" && head === "autopilot" && id === "confirm") {
      confirmed = true;
      return { status: 200, body: modes() };
    }
    if (method === "GET" && head === "trust") return { status: 200, body: trust(young) };
    if (method === "GET" && head === "guard" && id === "targets") return { status: 200, body: guardsEmpty ? { ...TARGETS, items: [] } : TARGETS };
    if (method === "GET" && head === "classes" && !id) {
      const scope = scopeId(query);
      if (!("id" in scope)) return scope;
      const bad = classes === "invalid";
      const view: CrewClassesView = {
        thread: scope.id,
        commit: COMMIT,
        blob: BLOB,
        worktree: "feat/crew-map",
        built_in: "Everything else",
        rules: bad ? [] : RULES,
        problems: bad ? PROBLEMS : [],
        notes: classes === "pinned" ? ["default branch changed: the default branch origin/main now points at bbbbbbbbbbbb, which does not descend from the commit Orbyn remembered, aaaaaaaaaaaa. Ask a person to confirm the new default branch before a task starts.. Every engine is blocked until a person confirms or resets the remembered default branch."] : [],
        working_copy_differs: classes === "note",
        working_copy_note: classes === "note" ? "This checkout's copy of the file differs from the committed one. An edit is not in force until it is committed." : null,
      };
      return { status: 200, body: view };
    }
    if (method === "GET" && head === "classes" && id === "test") {
      const scope = scopeId(query);
      if (!("id" in scope)) return scope;
      // `path` repeated, or one per line.
      const paths = query.getAll("path").flatMap((one) => one.split("\n"));
      if (paths.length < 1 || paths.length > 10) return { status: 400, body: { code: "invalid", message: "give 1 to 10 paths" } };
      const bad = classes === "invalid";
      const test: CrewClassTest = { thread: scope.id, commit: COMMIT, blob: BLOB, problems: bad ? PROBLEMS : [], paths: paths.map((one) => testPath(one, bad ? [] : RULES, bad ? PROBLEMS : [])) };
      return { status: 200, body: test };
    }
    if (method === "GET" && head === "guard" && id === "test") {
      const command = query.get("command");
      if (!command || command.length > 2000) return { status: 400, body: { code: "invalid", message: "give a command of 1 to 2000 characters" } };
      const destructive = /\b(DROP|TRUNCATE|DELETE)\b/i.test(command);
      const staging = /staging-db/.test(command);
      const out: GuardTest = destructive
        ? staging
          ? { command, verdict: "exempt", category: "database", matched_by: "psql: DELETE", target: "staging-db.internal", local: false, production_linked: false, matched_entry: TARGETS.items[2] }
          : { command, verdict: "guarded", category: "database", matched_by: "psql: DROP", target: "prod-db-1", local: false, production_linked: true, matched_entry: TARGETS.items[0] }
        : { command, verdict: "not_destructive", local: false, production_linked: false };
      return { status: 200, body: out };
    }
    if (method === "GET" && head === "route" && id) {
      if (id.length > 96 || !/^[A-Za-z0-9_:.-]+$/.test(id) || id.startsWith(".")) return { status: 400, body: { code: "invalid", message: "that id is not valid" } };
      if (id !== "task-redirect") return { status: 404, body: { code: "not_found", message: "task not found" } };
      return { status: 200, body: routeView(route ?? "blocked") };
    }
    return { status: 404, body: { code: "not_found", message: `No mock for ${method} ${path}.` } };
  }

  return { reset, handle };
}
