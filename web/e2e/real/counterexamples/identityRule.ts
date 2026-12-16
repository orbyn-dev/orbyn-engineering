/**
 * Reference judge for the Counterexamples `identity` rule, over `CounterexampleSample` frames.
 *
 * The product rule (lead clarification, 16 Dec 2026): the visible DETAIL heading, visible BODY
 * and ENABLED action targets must belong to the same item. The selected row need not equal the
 * detail while a loading/checking state is shown: either a blank panel (detail/body/actions
 * absent) or the previous item clearly labelled (detail = body = previous, actions empty) is a
 * legitimate loading frame. When a frame is not loading, a selected row that names a different
 * item than the detail is a `detailMismatch`.
 *
 * Violation kinds match `ViolationKind` in `orbyn-contracts::crew::counterexamples`:
 * bodyMismatch, actionMismatch, detailMismatch (frame), and notCompleted (run outcome).
 *
 * The Rust engine (`orbyn-crew::counterexamples`) will own the authoritative judgement; this
 * module is the reference behaviour exercised by the real browser and the hand-authored fixture.
 */
import type { CounterexampleSample, FrameViolation, IdentityViolationKind } from "./observer";

export type RunViolationKind = IdentityViolationKind | "notCompleted";

export interface IdentityJudgeOptions {
  /** The requested item key (e.g. "new"). Completion must be observed for this item. */
  target?: string;
  /** Seqs the observer took at a DOM-mutation boundary; other seqs are frame boundaries. */
  mutationBoundaries?: readonly number[];
}

export interface IdentityVerdict {
  rule: "identity";
  verdict: "pass" | "fail" | "inconclusive";
  /** Primary violation: earliest frame mismatch, or `notCompleted` when no completion was seen. */
  violation: RunViolationKind | null;
  target: string | null;
  /** True when a completed frame for `target` (or any item without a target) was observed. */
  completed: boolean;
  loadingFrames: number;
  sampleCount: number;
  /** One entry per violating frame, in sample order. */
  violations: FrameViolation[];
  /** Earliest divergence: the frame and its violation. */
  earliest: { sample: CounterexampleSample; violation: FrameViolation } | null;
  /** A mismatch seen at a frame boundary is visible; a mutation-only mismatch may not have painted. */
  evidenceClass: "none" | "mutation-only" | "frame-boundary";
  mutationBoundaryViolations: number;
  frameBoundaryViolations: number;
  reason: string;
}

const quote = (value: string | undefined): string => (value === undefined ? "none" : value);

/** Same classifier as the observer's in-page `classify`, so observer and judge violations match. */
export function classifySample(sample: CounterexampleSample): { kind: IdentityViolationKind; kinds: IdentityViolationKind[]; message: string } | null {
  const actions = sample.actions;
  const selected = sample.selected;
  const detail = sample.detail;
  const body = sample.body;
  const reasons: string[] = [];
  const kinds: IdentityViolationKind[] = [];
  if (body !== undefined && (detail === undefined || body !== detail)) {
    kinds.push("bodyMismatch");
    reasons.push(detail === undefined
      ? "body " + quote(body) + " is visible while the detail names no item"
      : "body " + quote(body) + " does not match detail " + quote(detail));
  }
  const strayActions = detail === undefined ? actions : actions.filter((target) => target !== detail);
  // Enabled actions while another row is selected are an action mismatch even during a loading
  // transition: a loading frame passes only when the previous item is labelled and its actions are
  // off, matching the production judge.
  const wrongOwnerActions = actions.length > 0 && selected !== undefined && detail !== undefined && selected !== detail;
  if (strayActions.length > 0 || wrongOwnerActions) {
    kinds.push("actionMismatch");
    reasons.push(detail === undefined
      ? "enabled action targets [" + strayActions.join(", ") + "] while the detail names no item"
      : wrongOwnerActions
        ? "enabled actions for " + quote(detail) + " while " + quote(selected) + " is selected"
        : "enabled action targets [" + strayActions.join(", ") + "] do not match detail " + quote(detail));
  }
  if (!sample.loading && sample.selected !== undefined && detail !== undefined && sample.selected !== detail) {
    kinds.push("detailMismatch");
    reasons.push("selected row " + quote(sample.selected) + " while the detail names " + quote(detail));
  }
  if (kinds.length === 0) return null;
  const message = reasons.join("; ") + " (selected=" + quote(sample.selected) + ", detail=" + quote(detail) + ", body=" + quote(body) + ", actions=[" + actions.join(", ") + "], loading=" + sample.loading + ")";
  return { kind: kinds[0] ?? "bodyMismatch", kinds, message };
}

/**
 * Judge the identity rule over every sampled frame.
 * - fail: at least one frame violated the rule; the earliest divergence is reported.
 * - pass: no frame violated the rule and completion was observed (for `target` when given).
 * - inconclusive: no violation, but completion was never observed (`notCompleted`); an empty page
 *   or a reply that never landed can never pass.
 */
export function judgeIdentity(samples: readonly CounterexampleSample[], options: IdentityJudgeOptions = {}): IdentityVerdict {
  const target = options.target ?? null;
  const mutationSet = new Set(options.mutationBoundaries ?? []);
  const violations: FrameViolation[] = [];
  let earliest: { sample: CounterexampleSample; violation: FrameViolation } | null = null;
  let loadingFrames = 0;
  for (const sample of samples) {
    if (sample.loading) loadingFrames += 1;
    const hit = classifySample(sample);
    if (hit === null) continue;
    const violation: FrameViolation = { seq: sample.seq, tMs: sample.tMs, phase: sample.phase, kind: hit.kind, kinds: hit.kinds, message: hit.message };
    violations.push(violation);
    if (earliest === null) earliest = { sample, violation };
  }
  // Completion needs the requested item as selected row, detail heading and body, not only a
  // completed flag on the selected row; this matches the production judge.
  const completed = samples.some((sample) =>
    sample.completed &&
    sample.detail !== undefined &&
    sample.selected === sample.detail &&
    sample.body === sample.selected &&
    (target === null || sample.selected === target));
  const mutationBoundaryViolations = violations.filter((violation) => mutationSet.has(violation.seq)).length;
  const frameBoundaryViolations = violations.length - mutationBoundaryViolations;
  const evidenceClass: IdentityVerdict["evidenceClass"] = violations.length === 0 ? "none" : frameBoundaryViolations > 0 ? "frame-boundary" : "mutation-only";
  const described = target === null ? "the requested item" : target;
  if (violations.length > 0 && earliest !== null) {
    const first = violations[0] as FrameViolation;
    return {
      rule: "identity",
      verdict: "fail",
      violation: first.kind,
      target,
      completed,
      loadingFrames,
      sampleCount: samples.length,
      violations,
      earliest,
      evidenceClass,
      mutationBoundaryViolations,
      frameBoundaryViolations,
      reason: first.kind + " at seq " + first.seq + " (" + first.phase + "): " + first.message,
    };
  }
  if (completed) {
    return {
      rule: "identity",
      verdict: "pass",
      violation: null,
      target,
      completed,
      loadingFrames,
      sampleCount: samples.length,
      violations,
      earliest: null,
      evidenceClass,
      mutationBoundaryViolations,
      frameBoundaryViolations,
      reason: "completion of " + described + " observed with no identity violation",
    };
  }
  return {
    rule: "identity",
    verdict: "inconclusive",
    violation: "notCompleted",
    target,
    completed,
    loadingFrames,
    sampleCount: samples.length,
    violations,
    earliest: null,
    evidenceClass,
    mutationBoundaryViolations,
    frameBoundaryViolations,
    reason: "completion of " + described + " was not observed; frames alone cannot pass",
  };
}
