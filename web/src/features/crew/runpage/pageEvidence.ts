// What a page check observed, as plain lines for the check row (frames pagecheck-preview, -a11y, -performance, -visual). The read
// carries counts, a metric name, rule ids and up to a few console lines, already capped and scrubbed by the service; they are cleaned
// again here, and a number that is not a whole non-negative number is left out. Nothing is drawn from the screenshot: no route serves it.
import type { PageDetail } from "../../../generated/PageDetail";

const MOST_ERRORS = 3;
const MOST_RULES = 10;
const TEXT_CAP = 160;

const whole = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const count = (value: number): string => value.toLocaleString("en-US");
const plural = (value: number, one: string, many = `${one}s`): string => `${count(value)} ${value === 1 ? one : many}`;
type Clean = (text: string, cap: number) => string;
const texts = (list: unknown, most: number, clean: Clean): string[] =>
  (Array.isArray(list) ? list : []).filter((item): item is string => typeof item === "string").slice(0, most).map((item) => clean(item, TEXT_CAP)).filter((item) => item !== "");

export function pageEvidenceCut(page: PageDetail | null | undefined): boolean {
  return !!page?.truncated ||
    (page?.kind === "preview" && page.first_errors?.length > MOST_ERRORS) ||
    (page?.kind === "accessibility" && page.rules?.length > MOST_RULES);
}

/** The lines under a page check's row; none when the read carried no detail (an older run, or another kind of check). */
export function pageEvidence(page: PageDetail | null | undefined, clean: Clean): string[] {
  if (!page || typeof page !== "object") return [];
  const lines: string[] = [];
  switch (page.kind) {
    case "preview": {
      if (whole(page.status)) lines.push(`The page answered ${page.status}.`);
      if (whole(page.console_errors)) lines.push(page.console_errors === 0 ? "No console errors." : `${plural(page.console_errors, "console error")}.`);
      for (const line of texts(page.first_errors, MOST_ERRORS, clean)) lines.push(`Console: ${line}`);
      break;
    }
    case "accessibility": {
      if (whole(page.violations)) lines.push(page.violations === 0 ? "No violations." : `${plural(page.violations, "violation")}.`);
      const impacts = ([["Critical", page.critical], ["Serious", page.serious], ["Moderate", page.moderate], ["Minor", page.minor]] as const)
        .filter(([, value]) => whole(value) && value > 0).map(([name, value]) => `${name} ${count(value as number)}`);
      if (impacts.length > 0) lines.push(impacts.join(" · "));
      const rules = texts(page.rules, MOST_RULES, clean);
      if (rules.length > 0) lines.push(`Rules: ${rules.join(", ")}`);
      break;
    }
    case "performance": {
      const metric = clean(typeof page.metric === "string" ? page.metric : "", 60);
      const unit = clean(typeof page.unit === "string" ? page.unit : "", 20);
      if (whole(page.measured) && whole(page.limit)) {
        lines.push(`${metric || "Measured"}: ${count(page.measured)}${unit ? ` ${unit}` : ""} against a limit of ${count(page.limit)}${unit ? ` ${unit}` : ""}.`);
      }
      break;
    }
    case "visual": {
      if (whole(page.differing_pixels) && whole(page.total_pixels)) lines.push(`${count(page.differing_pixels)} of ${count(page.total_pixels)} pixels differ.`);
      if (whole(page.limit_ppm)) lines.push(`The limit is ${count(page.limit_ppm)} per million pixels.`);
      break;
    }
    default:
      return [];
  }
  if (lines.length > 0 && page.truncated === true) lines.push("The service cut this list to fit.");
  return lines;
}
