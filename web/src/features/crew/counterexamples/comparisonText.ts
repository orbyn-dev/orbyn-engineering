// Pure reading and copy helpers for the Counterexamples cards. Every sentence is derived from
// recorded frames and labels; nothing here invents a state or a timing.

import type { ComparisonFrame } from "../../../generated/ComparisonFrame";
import type { ComparisonQuestion } from "../../../generated/ComparisonQuestion";
import type { ComparisonVersionResult } from "../../../generated/ComparisonVersionResult";
import type { CounterexampleComparisonView } from "../../../generated/CounterexampleComparisonView";

export type Labels = Map<string, string>;

export function labelsFor(items: readonly { key: string; label: string }[] | null | undefined): Labels {
  return new Map((items ?? []).map((item) => [item.key, item.label]));
}

export function labelOf(key: string | null | undefined, labels: Labels): string | null {
  if (!key) return null;
  return labels.get(key) ?? key;
}

/** One plain sentence for a recorded visible state. Synthetic item labels only. */
export function describeVisible(frame: ComparisonFrame, labels: Labels): string {
  const selected = labelOf(frame.selected, labels);
  const detail = labelOf(frame.detail, labels);
  const body = labelOf(frame.body, labels);
  const actions = frame.actions.map((key) => labelOf(key, labels)).filter((one): one is string => one !== null);
  if (frame.loading) {
    if (!detail && !body) return `Loading: the panel is blank${selected ? ` while ${selected} is selected` : ""}.`;
    const shown = detail ?? body;
    return `Loading: ${shown} stays visible with its own label${actions.length === 0 ? " and its actions are off" : ""}${selected && selected !== shown ? ` while ${selected} is selected` : ""}.`;
  }
  if (detail && body && detail !== body) {
    return `Mismatch: the header says ${detail}${selected ? ` and ${selected} is selected` : ""}, but the body belongs to ${body}${actions.length > 0 ? ` and an enabled action belongs to ${actions.join(", ")}` : ""}.`;
  }
  if (detail && body) {
    return `${detail} is shown: the header and body both belong to ${detail}${actions.length > 0 ? ` and enabled actions belong to ${actions.join(", ")}` : " and no action is enabled"}.`;
  }
  if (selected && detail && selected !== detail) return `The selected row is ${selected} while the header says ${detail}.`;
  if (!detail && !body) return "Nothing is shown yet.";
  return `The header names ${detail ?? "nothing"} and the body belongs to ${body ?? "nothing"}.`;
}

function sameFrame(first: ComparisonFrame, second: ComparisonFrame): boolean {
  return (
    first.loading === second.loading &&
    (first.selected ?? null) === (second.selected ?? null) &&
    (first.detail ?? null) === (second.detail ?? null) &&
    (first.body ?? null) === (second.body ?? null) &&
    first.actions.join("|") === second.actions.join("|")
  );
}

export function stepsOf(question: ComparisonQuestion): number {
  return Math.max(question.first.frames.length, question.second.frames.length);
}

function frameSentence(frame: ComparisonFrame | undefined, labels: Labels): string {
  return frame ? describeVisible(frame, labels) : "the recorded states end here.";
}

/** One caption for the synchronized timeline; identical frames read as "Both fixes". */
export function describeStep(question: ComparisonQuestion, index: number, labels: Labels): string {
  const first = question.first.frames[index];
  const second = question.second.frames[index];
  if (!first && !second) return "No further recorded states.";
  if (first && second && sameFrame(first, second)) return `Both fixes: ${describeVisible(first, labels)}`;
  return `Fix 1: ${frameSentence(first, labels)} Fix 2: ${frameSentence(second, labels)}`;
}

/** The still-frame reading of the replay: before, at the difference, and at the end. */
export function explainDifference(question: ComparisonQuestion, labels: Labels): { term: string; detail: string }[] {
  const steps = stepsOf(question);
  const at = Math.min(Math.max(0, question.difference.index), Math.max(0, steps - 1));
  const rows: { term: string; detail: string }[] = [];
  rows.push({
    term: "Before the difference",
    detail: at <= 0 ? "Both fixes start from the same visible state." : describeStep(question, at - 1, labels),
  });
  rows.push({
    term: "At the difference",
    detail: `Fix 1: ${frameSentence(question.first.frames[at], labels)} Fix 2: ${frameSentence(question.second.frames[at], labels)}`,
  });
  if (steps - 1 > at) {
    rows.push({ term: "At the end", detail: describeStep(question, steps - 1, labels) });
  }
  rows.push({
    term: "Both fixes",
    detail: `Both fixes passed the rule on this replay. They differ only in the visible state at step ${at + 1}.`,
  });
  return rows;
}

export function choiceDescription(question: ComparisonQuestion, side: "first" | "second", labels: Labels): string {
  const steps = stepsOf(question);
  const at = Math.min(Math.max(0, question.difference.index), Math.max(0, steps - 1));
  const frame = side === "first" ? question.first.frames[at] : question.second.frames[at];
  return `At the difference: ${frameSentence(frame, labels)}`;
}

export function violationWords(violation: string | null | undefined): string {
  switch (violation) {
    case "bodyMismatch": return "body mismatch";
    case "actionMismatch": return "action mismatch";
    case "detailMismatch": return "detail mismatch";
    case "notCompleted": return "not completed";
    case "observerMissing": return "observer missing";
    case "fixtureError": return "fixture error";
    case "timedOut": return "timed out";
    default: return violation ?? "no violation recorded";
  }
}

export function comparisonPill(view: CounterexampleComparisonView): { tone: string; label: string } {
  const { comparison, stale } = view;
  const open = comparison.state === "awaitingDecision" || comparison.state === "deferred";
  if (open && stale) return { tone: "is-warn", label: "Needs replay" };
  switch (comparison.state) {
    case "running": return { tone: "is-idle", label: "Comparing…" };
    case "awaitingDecision": return { tone: "is-warn", label: "Needs you" };
    case "deferred": return { tone: "is-warn", label: "Still open" };
    case "decided": return { tone: "is-ok", label: "Rule saved" };
    case "acceptedBoth": return { tone: "is-ok", label: "Both valid" };
    case "dismissed": return { tone: "is-idle", label: "Dismissed" };
    case "inconclusive": return { tone: "is-warn", label: "Inconclusive" };
    case "noQuestion":
      switch (comparison.classification) {
        case "interaction": return { tone: "is-fail", label: "Interaction" };
        case "preExisting": return { tone: "is-warn", label: "Pre-existing" };
        case "investigateA":
        case "investigateB":
        case "investigateBoth": return { tone: "is-warn", label: "Investigate" };
        case "inconclusive": return { tone: "is-warn", label: "Inconclusive" };
        default: return { tone: "is-ok", label: "No question" };
      }
  }
}

export function versionSummary(version: ComparisonVersionResult): { tone: string; label: string; detail: string } {
  const failures = version.repeats > 0 ? `${version.failures} of ${version.repeats} repeats failed` : "no repeats recorded";
  switch (version.status) {
    case "pass":
      return { tone: "is-ok", label: "Pass", detail: version.repeats > 0 ? `${version.repeats} repeats passed` : "observed once" };
    case "confirmedFailure":
      return { tone: "is-fail", label: "Fails", detail: `${failures} · ${violationWords(version.violation)}` };
    case "unconfirmedFailure":
      return { tone: "is-warn", label: "Unconfirmed", detail: `${failures} · ${violationWords(version.violation)}` };
    case "inconclusive":
      return { tone: "is-warn", label: "Inconclusive", detail: version.reason ?? "no usable observation" };
  }
}

export function answerCopy(view: CounterexampleComparisonView): { tone: string; label: string; text: string } | null {
  const answer = view.comparison.answer;
  if (!answer) return null;
  switch (answer.choice) {
    case "chooseFix1":
    case "chooseFix2": {
      const saved = answer.ruleSummary ?? "The chosen behavior is now the rule.";
      return { tone: "is-ok", label: "Rule saved", text: `${saved} Future changes must do the same.` };
    }
    case "acceptBoth":
      return { tone: "is-ok", label: "Both valid", text: "Both fixes are accepted on this comparison; no project rule was saved." };
    case "decideLater":
      return { tone: "is-warn", label: "Still open", text: "No rule saved. The question stays open; I’ll ask again when you’re ready." };
    case "dismiss":
      return { tone: "is-idle", label: "Dismissed", text: "No rule was recorded. The question is closed; the finding and repair stay open." };
    default:
      return null;
  }
}

export function fixtureName(fixture: string): string {
  if (fixture === "reviewsSwitchIdentity") return "reviews.switch-identity.v1";
  if (fixture === "reviewsSwitchIdentityFixture") return "reviews.switch-identity-fixture.v1";
  if (fixture === "issuesSwitchIdentity") return "issues.switch-identity.v1";
  if (fixture === "inboxDraftPreservation") return "inbox.draft-preservation.v1";
  if (fixture === "chiefModelInheritance") return "chief.model-inheritance.v1";
  return fixture;
}

/** Fixture-aware surface words shared by the finding and comparison cards. */
export interface SurfaceCopy {
  open: string;
  body: string;
  empty: string;
  name: string;
}

export function surfaceFor(fixture: string | null | undefined): SurfaceCopy {
  if (fixture === "issuesSwitchIdentity") {
    return { open: "Open Issues", body: "Synthetic issue body", empty: "No issue shown", name: "Issues" };
  }
  if (fixture === "inboxDraftPreservation") {
    return { open: "Open Inbox", body: "Synthetic draft", empty: "No draft shown", name: "Inbox" };
  }
  if (fixture === "chiefModelInheritance") {
    return { open: "Open chat", body: "Visible selection", empty: "No selection shown", name: "Chief selection" };
  }
  if (fixture === "reviewsSwitchIdentity" || fixture === "reviewsSwitchIdentityFixture" || fixture == null) {
    return { open: "Open Reviews", body: "Synthetic review body", empty: "No review shown", name: "Reviews" };
  }
  return { open: "Open surface", body: "Synthetic body", empty: "Nothing shown", name: fixture };
}

export function shortRevision(value: string | null | undefined): string {
  if (!value) return "revision unknown";
  return value === "runner" ? "runner tree" : `rev ${value.slice(0, 8)}`;
}

export function repeatsOf(view: CounterexampleComparisonView): string {
  const repeats = Math.max(0, ...view.comparison.versions.map((version) => version.repeats));
  return repeats > 0 ? `${repeats} repeats each` : "no repeats recorded";
}

/** One sentence for the first recorded failing frame across the four versions, if any. */
export function recordedFailure(view: CounterexampleComparisonView, labels: Labels): string | null {
  for (const version of view.comparison.versions) {
    if (version.status !== "confirmedFailure" && version.status !== "unconfirmedFailure") continue;
    const sample =
      version.earliest ??
      version.timeline.find((one) => !!one.detail && !!one.body && one.detail !== one.body) ??
      version.timeline[0];
    if (!sample) continue;
    const frame: ComparisonFrame = {
      selected: sample.selected,
      detail: sample.detail,
      body: sample.body,
      actions: sample.actions,
      loading: sample.loading,
    };
    return `Recorded failing frame for ${version.label}: ${describeVisible(frame, labels)}`;
  }
  return null;
}
