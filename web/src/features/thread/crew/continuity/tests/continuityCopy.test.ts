import { describe, expect, it } from "vitest";
import type { CrewGoal } from "../../../../../generated/CrewGoal";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import {
  CONTINUE_RESUME_COPY,
  STOP_RELOAD_CAVEAT,
  STOP_RELOAD_LIVE_CAVEAT,
  cancelledRunStopView,
  continueCopy,
  currentStepOf,
  goalPauseView,
  policyView,
  shouldConfirmStop,
  stopLabelOf,
  turnWindowView,
} from "../../../../crew";

const continuousPolicy = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({
  saved_policy: { mode: "continuous", version: 1 },
  effective_policy: { mode: "continuous", version: 1 },
  fallback: false,
  turn_budget: 20,
  chief_wake_ceiling: 20,
  ...over,
});

describe("continuityCopy continuous-only mappings", () => {
  it("maps known policies to Continuous and absent policies to Unknown with zero Finite strings", () => {
    const continuous = policyView(continuousPolicy());
    expect(continuous).toMatchObject({
      known: true,
      effective: "continuous",
      effectiveLabel: "Continuous",
      ceiling: 20,
      tone: "continuous",
      chip: "Continuous · no turn limit",
      policyLine: "Policy: Continuous · no turn limit",
    });

    const legacy = policyView(continuousPolicy({ saved_policy: null }));
    expect(legacy).toMatchObject({ known: true, effective: "continuous", tone: "continuous" });

    const unknown = policyView(null);
    expect(unknown).toMatchObject({
      known: false,
      effective: "unknown",
      effectiveLabel: "Unknown",
      ceiling: null,
      tone: "unknown",
      chip: "Policy: Unknown",
      policyLine: "Policy: Unknown",
    });
  });

  it("formats turn counts cleanly without inventing a finite denominator", () => {
    expect(turnWindowView({ turnsUsed: 24 })).toEqual({
      known: true,
      label: "Turns 24",
      turnsUsed: 24,
    });
    expect(turnWindowView({ turnsUsed: 0 })).toMatchObject({ known: true, label: "Turns 0" });
    for (const bad of [{ turnsUsed: null }, { turnsUsed: undefined }, { turnsUsed: Number.NaN }]) {
      expect(turnWindowView(bad)).toMatchObject({ known: false, label: "Turns Unknown" });
    }
  });

  it("maps closed stop codes accurately and never invents a human stop from free text", () => {
    expect(stopLabelOf("repeated_failure").label).toBe("Stopped · repeated failure");
    expect(stopLabelOf("unacknowledged_stall").label).toBe("Stopped · unacknowledged stall");
    expect(stopLabelOf("write_outcome_unknown").label).toBe("Stopped · write outcome unknown");
    expect(stopLabelOf("stalled").label).toBe("Stopped · stalled");
    expect(stopLabelOf("restart_interrupted")).toMatchObject({ label: "Restart interrupted", liveHumanStop: false });
    expect(stopLabelOf("failed")).toMatchObject({ label: "Failed", tone: "danger" });
    expect(stopLabelOf("stopped")).toMatchObject({ label: "Stopped", tone: "muted" });
    const human = stopLabelOf("stopped_by_you");
    expect(human).toMatchObject({ label: "Stopped · Stopped by you", liveHumanStop: true, code: "stopped_by_you" });
    expect(human.caveat).toBeNull();
    const liveOverStopped = stopLabelOf("stopped", { liveHumanStop: true });
    expect(liveOverStopped).toMatchObject({ label: "Stopped · Stopped by you", liveHumanStop: true, code: "stopped" });
    expect(liveOverStopped.caveat).toContain("after reload");
    expect(stopLabelOf("failed", { liveHumanStop: true })).toMatchObject({ label: "Failed", liveHumanStop: false });
    expect(stopLabelOf(null, { statusLabel: "Stopped because user asked" })).toMatchObject({ label: "Stopped", tone: "muted", liveHumanStop: false });
    expect(stopLabelOf(null, { statusLabel: "Failed: context overflow" })).toMatchObject({ label: "Failed", tone: "danger" });
  });

  it("builds explicit Continue copy without turn-window or Finite phrasing", () => {
    const c = continueCopy("U2");
    expect(c.label).toBe("Continue U2");
    expect(c.explicit).toBe("Continue U2 resumes this task explicitly; the goal stays Active.");
    expect(c.direct).toBe("Continue U2 resumes the same eligible session explicitly; one-shot children stay read-only.");
    expect(c.noSilent).toBe("No silent re-run. The goal stays Active.");
    expect(continueCopy("U2", { goalActive: false }).explicit).toBe("Continue U2 resumes this task explicitly.");
  });

  it("keeps the goal summary authoritative and only emits a code chip when supplied", () => {
    const goal: Pick<CrewGoal, "state" | "summary"> = {
      state: "paused",
      summary: "A worker was stopped. Review its changes before resuming.",
    };
    const freeText = goalPauseView(goal, { state: "paused", pause_code: null, stop_code: null });
    expect(freeText).toMatchObject({
      state: "paused",
      pauseReason: "A worker was stopped. Review its changes before resuming.",
      pauseCode: null,
      codeLabel: null,
      resumeAllowed: true,
      summaryAuthoritative: true,
      stopIsHuman: false,
    });
    expect(freeText.resumeCopy).toBe(CONTINUE_RESUME_COPY);
    const coded = goalPauseView(goal, { state: "paused", pause_code: "wake_ceiling_reached", stop_code: null });
    expect(coded).toMatchObject({ pauseCode: "wake_ceiling_reached", codeLabel: "Wake ceiling reached", resumeAllowed: true });
    const stopped = goalPauseView({ state: "stopped", summary: "Stopped by you." }, { state: "stopped", pause_code: null, stop_code: "stopped_by_you" });
    expect(stopped).toMatchObject({ state: "stopped", stopIsHuman: true, resumeAllowed: false, codeLabel: "Stopped · Stopped by you" });
  });

  it("extracts only an active plan item as the current step; pending is Unknown", () => {
    expect(currentStepOf([{ text: "Pending only", status: "pending" }])).toBe("Unknown");
    expect(currentStepOf([{ text: "Done", status: "completed" }, { text: "Doing", status: "in_progress" }])).toBe("Doing");
    expect(currentStepOf([{ text: "Working", status: "active" }])).toBe("Working");
    expect(currentStepOf([])).toBe("Unknown");
  });

  it("confirms a stop for known continuous policies and stops directly for null/unknown", () => {
    expect(shouldConfirmStop(continuousPolicy())).toBe(true);
    expect(shouldConfirmStop(null)).toBe(false);
  });

  it("maps a cancelled run's closed/live human-stop input", () => {
    expect(cancelledRunStopView({ goalStatus: { state: "stopped", pause_code: null, stop_code: "stopped_by_you" }, liveBotIds: [] })).toEqual({ liveHumanStop: false, stopCode: "stopped_by_you" });
    expect(cancelledRunStopView({ goalStatus: null, liveBotIds: ["build"] })).toEqual({ liveHumanStop: true, stopCode: null });
    expect(cancelledRunStopView({ goalStatus: null, liveBotIds: [] })).toEqual({ liveHumanStop: false, stopCode: null });
  });

  it("never emits Finite or forbidden internal jargon in continuityCopy exports", () => {
    const samples = [
      CONTINUE_RESUME_COPY,
      STOP_RELOAD_CAVEAT,
      STOP_RELOAD_LIVE_CAVEAT,
      stopLabelOf("stopped", { liveHumanStop: true }).caveat ?? "",
      policyView(continuousPolicy()).chip,
      policyView(continuousPolicy()).policyLine,
      turnWindowView({ turnsUsed: 20 }).label,
      continueCopy("Builder").explicit,
      continueCopy("Builder").direct,
    ].join("\n");
    expect(samples).not.toMatch(/\bFinite\b/i);
    expect(samples).not.toContain("design-ahead read projection");
    expect(samples).not.toContain("SessionWorker");
  });
});
