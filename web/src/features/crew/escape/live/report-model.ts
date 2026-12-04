import type { EscapeReport } from "../../../../generated/EscapeReport";
import type { EscapeReportList } from "../../../../generated/EscapeReportList";
import type { EscapeReportRow } from "../../../../generated/EscapeReportRow";
import { count } from "./model";

/** The only windows the report answers. A person picks one of these; 60 is the service's own default. */
export const WINDOWS = [30, 60, 90] as const;
export const DEFAULT_WINDOW = 60;
export const isWindow = (days: number): boolean => (WINDOWS as readonly number[]).includes(days);

/** A week's Monday (unix seconds, UTC) as "7 Sep". The report counts weeks in UTC, so the label does too. */
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;
export const weekLabel = (unix: number): string => {
  const at = new Date(unix * 1000);
  return `${at.getUTCDate()} ${MONTHS[at.getUTCMonth()]}`;
};

/** A rate is confirmed escapes over merges, as a fraction. Shown to one decimal, so 0 reads 0.0%, which is not a missing rate. */
export const percent = (rate: number): string => `${(rate * 100).toFixed(1)}%`;

const plural = (n: number, one: string, many: string) => (n === 1 ? one : many);
export const mergesOf = (n: number): string => `${count(n)} ${plural(n, "merge", "merges")}`;

/** What a row reads in its Rate cell: a figure, Not enough merges yet with how many it has, or Not measured where merges are not recorded. */
export type RateCell = { kind: "rate"; text: string } | { kind: "low"; have: string; need: number } | { kind: "none" };
export function rateCell(row: EscapeReportRow, min: number): RateCell {
  if (row.merges === null) return { kind: "none" };
  if (row.rate !== null && !row.low_sample) return { kind: "rate", text: percent(row.rate) };
  return { kind: "low", have: mergesOf(row.merges), need: min };
}

/** The page's own low-sample test: the service sends low_sample per row, and no project-wide flag. */
export const isLowSample = (report: EscapeReport): boolean => report.merges < report.min_merges;

/**
 * The engine list in the order it is drawn: each engine row, then the model rows of that engine under it. The model rows
 * come after the engine rows in the report and share its 16-row cap; a model row whose engine row was cut is kept, after the
 * rest, and names its engine.
 */
export type Line = { row: EscapeReportRow; label: string; model: boolean };
export function engineLines(list: EscapeReportList): Line[] {
  const models = list.rows.filter((row) => row.model !== null);
  const used = new Set<EscapeReportRow>();
  const lines: Line[] = [];
  for (const row of list.rows) {
    if (row.model !== null) continue;
    lines.push({ row, label: row.key, model: false });
    for (const model of models) {
      if (model.key !== row.key) continue;
      used.add(model);
      lines.push({ row: model, label: model.model ?? "", model: true });
    }
  }
  for (const model of models) if (!used.has(model)) lines.push({ row: model, label: `${model.key} · ${model.model ?? ""}`, model: true });
  return lines;
}

/** A lane the report keys `unknown` is an escape with no lane recorded. */
export const laneLines = (list: EscapeReportList): Line[] => list.rows.map((row) => ({ row, label: row.key === "unknown" ? "Unknown" : row.key, model: false }));
export const plainLines = (list: EscapeReportList): Line[] => list.rows.map((row) => ({ row, label: row.key, model: false }));

/** A bar's height as a share of the busiest week, and the dark part as a share of the bar. Every share is a whole percent. */
export function barShares(merges: number, confirmed: number, busiest: number): { bar: number; dark: number } {
  const bar = busiest > 0 ? Math.max(0, Math.min(100, Math.round((merges / busiest) * 100))) : 0;
  const dark = merges > 0 ? Math.max(0, Math.min(100, Math.round((confirmed / merges) * 100))) : 0;
  return { bar, dark };
}
