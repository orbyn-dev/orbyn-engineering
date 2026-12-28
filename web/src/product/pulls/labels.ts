import type { PullRequest } from "../../api/types";
import type { PullChecks } from "../../generated/PullChecks";

/** The service says `pass` and `fail`; older stand-ins say `passing` and `failing`. */
export const checksOf = (state: string | null): "pass" | "fail" | "pending" | "none" =>
  state === "pass" || state === "passing" ? "pass" : state === "fail" || state === "failing" ? "fail" : state === "pending" ? "pending" : "none";

export type DotTone = "blue" | "red" | "ok" | "mute";

/** Precedence Failing, then Running, then Passing, as the Pull requests list reads checks. */
export function checksTone(pull: PullRequest): "fail" | "running" | "pass" | "skipped" | "none" | "unknown" {
  const counts = pull.checks;
  if (counts) {
    if (counts.failing > 0) return "fail";
    if (counts.running > 0) return "running";
    if (counts.passing > 0) return "pass";
    return counts.total > 0 ? "skipped" : "none";
  }
  const state = checksOf(pull.checks_state);
  if (state === "fail") return "fail";
  if (state === "pending") return "running";
  if (state === "pass") return "pass";
  return pull.checks_state === "none" ? "none" : "unknown";
}

/** The sentence under a row: "4 of 4 checks passed". Reports unavailable when counts and state are unreported. */
export function checksSummary(pull: PullRequest): { tone: ReturnType<typeof checksTone>; text: string } | null {
  const tone = checksTone(pull);
  const counts = pull.checks;
  if (tone === "unknown") return { tone, text: "Checks unavailable" };
  if (tone === "none") return { tone, text: "No checks" };
  if (!counts) return null;
  const noun = counts.total === 1 ? "check" : "checks";
  if (tone === "fail") return { tone, text: `${counts.failing} of ${counts.total} ${noun} failed` };
  if (tone === "running") return { tone, text: `${counts.total - counts.running} of ${counts.total} ${noun} done` };
  if (tone === "skipped") return { tone, text: "No checks ran" };
  return { tone, text: `${counts.passing} of ${counts.total} ${noun} passed` };
}

/** Open, not a draft, checks passing and mergeable: the Pull requests list's own rule. */
export const readyToMerge = (pull: PullRequest, mergeable: string | null | undefined) =>
  pull.state === "open" && !pull.draft && checksOf(pull.checks_state) === "pass" && mergeable === "mergeable";

/** The state word the row leads with: Open, Merged or Closed. A draft leads with its own label instead. */
export const stateWord = (pull: PullRequest): "Open" | "Merged" | "Closed" | null =>
  pull.draft ? null : pull.state === "merged" ? "Merged" : pull.state === "closed" ? "Closed" : "Open";

/** A dot for the chip: blue while checks run, red when one failed, quiet otherwise. */
export function chipDot(pulls: readonly PullRequest[]): DotTone {
  const tones = pulls.map(checksTone);
  if (tones.includes("fail")) return "red";
  if (tones.includes("running")) return "blue";
  return tones.some((tone) => tone === "pass") ? "ok" : "mute";
}

/** "#3" on GitHub and the other forges, "!3" for a GitLab merge request. */
export const numberLabel = (pull: Pick<PullRequest, "number" | "url">) => `${forgeName(pull.url) === "GitLab" ? "!" : "#"}${pull.number}`;

export const chipLabel = (pulls: readonly PullRequest[]) => (pulls.length === 1 ? numberLabel(pulls[0]!) : `PRs ${pulls.length}`);

/** The forge's name from a pull request's address, for the line that says it did not answer. */
export function forgeName(url: string | undefined): string {
  const host = (() => {
    try {
      return new URL(url ?? "").hostname;
    } catch {
      return "";
    }
  })();
  if (host.includes("github")) return "GitHub";
  if (host.includes("gitlab")) return "GitLab";
  if (host.includes("dev.azure") || host.includes("visualstudio")) return "Azure DevOps";
  if (host.includes("forgejo") || host.includes("codeberg")) return "Forgejo";
  return "The host";
}

export const WATCH_TIP =
  "Alerts on check failures, all checks passing, base conflicts, and others’ comments or reviews.";

/** What a pull request's checks say, from the counts the service carries. */
export interface ChecksWord {
  tone: "fail" | "running" | "pass" | "neutral" | "none";
  label: string;
  /** The tooltip's lines, when the failing checks do not all fit the label. */
  tip?: { title: string; lines: string[] };
}

/**
 * The one wording of a pull request's checks (Pull requests list and a linked pull request on an issue): Failing with the
 * first failing check and how many more, Running done of total, Passing, how many were skipped, No checks, No checks ran.
 * `nameLimit` cuts a long failing name for a row that has little room.
 */
export function checksWord(counts: PullChecks, nameLimit?: number): ChecksWord {
  if (counts.total === 0) return { tone: "none", label: "No checks" };
  if (counts.failing > 0) {
    const names = Array.isArray(counts.failing_names) ? counts.failing_names : [];
    const name = names[0] ?? "";
    const first = nameLimit !== undefined && name.length > nameLimit ? `${name.slice(0, nameLimit - 1)}\u2026` : name;
    const more = counts.failing - 1;
    const hidden = counts.failing - names.length;
    return {
      tone: "fail",
      label: `Failing${first ? ` \u00b7 ${first}` : ""}${more > 0 && first ? ` +${more}` : ""}`,
      ...(counts.failing > 1 || hidden > 0
        ? { tip: { title: "Failing", lines: [...names, ...(hidden > 0 ? [`and ${hidden} more`] : [])] } }
        : {}),
    };
  }
  if (counts.running > 0) return { tone: "running", label: `Running \u00b7 ${counts.total - counts.running} of ${counts.total}` };
  if (counts.passing === 0) return { tone: "neutral", label: "No checks ran" };
  const skipped = counts.total - counts.passing;
  return { tone: "pass", label: skipped > 0 ? `Passing \u00b7 ${skipped} skipped` : "Passing" };
}
