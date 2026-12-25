import type { EscapeReport } from "../src/generated/EscapeReport.ts";
import type { EscapeReportRow } from "../src/generated/EscapeReportRow.ts";
import type { EscapeReportWeek } from "../src/generated/EscapeReportWeek.ts";

/**
 * The escape report's mock (`GET /api/crew/escapes/report`), with the Crew Designs v407 sample figures. "figures" is the design's
 * 60 days (38 merges, 3 confirmed, 2 possible, 1 dismissed); "low" a repo under the minimum sample (6 merges); "quiet" a repo with
 * merges and no escape. Another window reads the weeks it touches: the same weeks, longer or shorter, with the engine and area
 * merges scaled to them. The service refuses any window but 30, 60 or 90 (the mock's caller does). The minimum sample is the stored one the caller passes (10 by default).
 */
export type ReportKind = "figures" | "low" | "quiet";

/** The Monday of 7 Sep 2026, UTC, and the merges, possible and confirmed escapes of the 14 weeks the 90 day window touches, oldest first. */
const MONDAY = Date.UTC(2026, 8, 7) / 1000 - 5 * 7 * 86_400;
const WEEKS: ReadonlyArray<readonly [number, number, number]> = [
  [1, 0, 0], [3, 0, 0], [4, 1, 0], [5, 0, 1], [4, 0, 0],
  [2, 0, 0], [4, 0, 0], [5, 0, 0], [3, 0, 0], [6, 0, 0], [4, 0, 0], [5, 0, 0], [5, 1, 0], [4, 1, 3],
];
const LOW_WEEKS: ReadonlyArray<readonly [number, number, number]> = [
  [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [1, 0, 0], [0, 0, 0], [1, 0, 0], [0, 0, 0], [1, 0, 0], [1, 0, 0], [0, 0, 0], [2, 0, 1],
];
const QUIET_WEEKS: ReadonlyArray<readonly [number, number, number]> = [
  [1, 0, 0], [1, 0, 0], [1, 0, 0], [1, 0, 0], [1, 0, 0],
  [2, 0, 0], [1, 0, 0], [2, 0, 0], [1, 0, 0], [2, 0, 0], [1, 0, 0], [2, 0, 0], [2, 0, 0], [1, 0, 0],
];
const WEEKS_OF: Record<number, number> = { 30: 5, 60: 9, 90: 14 };

const row = (key: string, merges: number | null, possible: number, confirmed: number, dismissed: number, min: number, model: string | null = null): EscapeReportRow => ({
  key,
  model,
  merges,
  possible,
  confirmed,
  dismissed,
  rate: merges !== null && merges >= min ? confirmed / merges : null,
  low_sample: merges === null || merges < min,
});

export function escapeReportOf(kind: ReportKind, days: number, asOfUnix: number, min = 10): EscapeReport {
  const table = kind === "figures" ? WEEKS : kind === "low" ? LOW_WEEKS : QUIET_WEEKS;
  const take = WEEKS_OF[days] ?? 9;
  const weeks: EscapeReportWeek[] = table.slice(table.length - take).map(([merges, possible, confirmed], index) => ({
    week_start: MONDAY + (table.length - take + index) * 7 * 86_400,
    merges,
    possible,
    confirmed,
  }));
  const merges = weeks.reduce((sum, week) => sum + week.merges, 0);
  // The design's 60 day rows; another window scales the merges of a row to its own total.
  const base = kind === "figures" ? 38 : kind === "low" ? 6 : 14;
  const scale = (n: number) => Math.round((n * merges) / base);
  // The 90 day window touches 5 more weeks than the 60 day one, and one more confirmed and one more possible escape fall in them.
  const wide = days === 90;
  const common = { project: "p-app", days, as_of: asOfUnix, min_merges: min, merges };
  if (kind === "figures") {
    return {
      ...common,
      possible: weeks.reduce((sum, week) => sum + week.possible, 0),
      confirmed: weeks.reduce((sum, week) => sum + week.confirmed, 0),
      dismissed: days === 90 ? 2 : 1,
      reverted: 2,
      gaps: { test_gap: wide ? 3 : 2, tooling_gap: 1, unset: 0 },
      checks: { added: 1, being_written: 1, failed: 0 },
      weeks,
      by_engine: {
        rows: [row("claude", scale(21), wide ? 2 : 1, 2, 1, min), row("codex", scale(12), 1, wide ? 2 : 1, 0, min), row("opencode", scale(5), 0, 0, 0, min)],
        truncated: false,
      },
      by_area: {
        rows: [row("web/app", scale(17), wide ? 2 : 1, 0, 0, min), row("web/auth", scale(14), 1, wide ? 4 : 3, 0, min), row("docs/guides", scale(9), 0, 0, 1, min), row("web/api", scale(6), 0, 0, 0, min)],
        truncated: false,
      },
      by_lane: { rows: [], truncated: false },
    };
  }
  if (kind === "low") {
    return {
      ...common,
      possible: 0,
      confirmed: 1,
      dismissed: 0,
      reverted: 0,
      gaps: { test_gap: 1, tooling_gap: 0, unset: 0 },
      checks: { added: 0, being_written: 0, failed: 0 },
      weeks,
      by_engine: { rows: [row("claude", scale(4), 0, 1, 0, min), row("codex", scale(2), 0, 0, 0, min)], truncated: false },
      by_area: { rows: [row("web/feed", scale(6), 0, 1, 0, min)], truncated: false },
      by_lane: { rows: [], truncated: false },
    };
  }
  return {
    ...common,
    possible: 0,
    confirmed: 0,
    dismissed: 0,
    reverted: 0,
    gaps: { test_gap: 0, tooling_gap: 0, unset: 0 },
    checks: { added: 0, being_written: 0, failed: 0 },
    weeks,
    by_engine: { rows: [row("claude", scale(9), 0, 0, 0, min), row("codex", scale(5), 0, 0, 0, min)], truncated: false },
    by_area: { rows: [row("web/app", scale(14), 0, 0, 0, min)], truncated: false },
    by_lane: { rows: [], truncated: false },
  };
}
