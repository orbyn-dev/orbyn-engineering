import { describe, expect, it } from "vitest";
import type { CrewGoal } from "../../../../../generated/CrewGoal";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import {
  ACTIVITY_RUN_LEGEND_ENTRIES,
  ACTIVITY_RUN_LEGEND_GOAL,
  ACTIVITY_RUN_LEGEND_HEADING,
  ACTIVITY_RUN_LEGEND_INTRO,
  ACTIVITY_RUN_LEGEND_LABEL,
  CONTINUE_RESUME_COPY,
  STOP_RELOAD_CAVEAT,
  STOP_RELOAD_LIVE_CAVEAT,
  cancelledRunStopView,
  continueCopy,
  currentStepOf,
  goalPauseView,
  policyView,
  runLimitView,
  shouldConfirmStop,
  stopLabelOf,
  turnWindowView,
} from "../../../../crew";
const finitePolicy = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({
  saved_policy: { mode: "finite", version: 1 },
  effective_policy: { mode: "finite", version: 1 },
  fallback: false,
  turn_budget: 20,
  chief_wake_ceiling: 4,
  ...over,
});
describe("Order 5 S2 continuityCopy mappings", () => {
  it("maps finite, continuous, legacy and unknown policies without inventing a fallback", () => {
    const finite = policyView(finitePolicy());
    expect(finite).toMatchObject({
      known: true,
      effective: "finite",
      effectiveLabel: "Finite",
      fallback: false,
      turnBudget: 20,
      ceiling: 4,
      tone: "finite",
      chip: "Finite · 20 turns",
      policyLine: "Policy: Finite · 20 turns",
      savedLimitChip: "Saved turn limit 20",
      fallbackAlert: null,
    });
    expect("projectionChip" in finite).toBe(false);
    expect("projectionNote" in finite).toBe(false);
    const continuous = policyView(finitePolicy({
      effective_policy: { mode: "continuous", version: 2 },
      saved_policy: { mode: "continuous", version: 2 },
    }));
    expect(continuous).toMatchObject({
      effective: "continuous",
      tone: "continuous",
      chip: "Continuous · no turn limit",
      policyLine: "Policy: Continuous · no turn limit",
      savedLimitChip: "saved turn limit 20 kept for a switch back to Finite",
      fallbackAlert: null,
    });
    // A legacy/missing saved policy is not a fallback; effective is still known.
    const legacy = policyView(finitePolicy({ saved_policy: null }));
    expect(legacy).toMatchObject({ known: true, fallback: false, savedVersion: null, tone: "finite" });
    const unknown = policyView(null);
    expect(unknown).toMatchObject({
      known: false,
      effective: "unknown",
      effectiveLabel: "Unknown",
      turnBudget: null,
      ceiling: null,
      tone: "unknown",
      chip: "Policy: Unknown",
      policyLine: "Policy: Unknown",
      savedLimitChip: null,
      fallbackAlert: null,
    });
  });
  it("builds the Finite fallback alert and chip from saved version + effective budget", () => {
    const fallback = policyView(finitePolicy({
      saved_policy: { mode: "finite", version: 2 },
      fallback: true,
    }));
    expect(fallback).toMatchObject({
      known: true,
      effective: "finite",
      fallback: true,
      savedVersion: 2,
      tone: "fallback",
      chip: "Finite fallback · 20 turns",
      policyLine: "Policy: Finite fallback · 20 turns",
    });
    expect(fallback.fallbackAlert).toMatchObject({
      title: "Running as Finite fallback",
      body: "This build doesn’t recognize this project’s saved execution policy (version 2). The saved policy is kept. Update Orbyn to use it.",
      kept: "Saved policy version 2 is preserved; no control here rewrites it to Finite.",
      updatesLabel: "Open app updates",
    });
    expect(fallback.fallbackAlert?.updatesHref).toContain("#/");
  });
  it("uses effective turns_used directly and never fabricates 20 of 20 or a turns denominator without readings", () => {
    expect(turnWindowView({ turnsUsed: 20, turnBudget: 20 })).toEqual({
      known: true,
      label: "Turns 20 of 20",
      note: "pauses at turn 21",
      turnsUsed: 20,
      turnBudget: 20,
    });
    expect(turnWindowView({ turnsUsed: 12, turnBudget: 20 })).toMatchObject({ label: "Turns 12 of 20", turnsUsed: 12 });
    expect(turnWindowView({ turnsUsed: 0, turnBudget: 20 })).toMatchObject({ known: true, label: "Turns 0 of 20" });
    for (const bad of [
      { turnsUsed: null, turnBudget: 20 },
      { turnsUsed: undefined, turnBudget: 20 },
      { turnsUsed: 20, turnBudget: null },
      { turnsUsed: Number.NaN, turnBudget: 20 },
      { turnsUsed: 20, turnBudget: 0 },
    ]) {
      expect(turnWindowView(bad)).toMatchObject({ known: false, label: "Turns Unknown", note: null });
    }
    // Usage-session totals are not an input to this helper at all.
    expect(Object.keys(turnWindowView({ turnsUsed: 20, turnBudget: 20 }))).not.toContain("turns");
  });
  it("maps closed stop codes exactly; null falls back only to an exact legacy label or live human stop", () => {
    expect(stopLabelOf("turn_budget")).toMatchObject({ label: "Stopped · turn budget", tone: "warn", code: "turn_budget", liveHumanStop: false });
    expect(stopLabelOf("repeated_failure").label).toBe("Stopped · repeated failure");
    expect(stopLabelOf("unacknowledged_stall").label).toBe("Stopped · unacknowledged stall");
    expect(stopLabelOf("write_outcome_unknown").label).toBe("Stopped · write outcome unknown");
    expect(stopLabelOf("stalled").label).toBe("Stopped · stalled");
    expect(stopLabelOf("restart_interrupted")).toMatchObject({ label: "Restart interrupted", liveHumanStop: false });
    expect(stopLabelOf("failed")).toMatchObject({ label: "Failed", tone: "danger" });
    expect(stopLabelOf("stopped")).toMatchObject({ label: "Stopped", tone: "muted" });
    const human = stopLabelOf("stopped_by_you");
    expect(human).toMatchObject({ label: "Stopped · Stopped by you", liveHumanStop: true, code: "stopped_by_you" });
    // A closed code is distinguishable on reload; no live-only caveat.
    expect(human.caveat).toBeNull();
    // Real direct-bot stop: P0 code `stopped` + a live observation -> the live human label wins.
    const liveOverStopped = stopLabelOf("stopped", { liveHumanStop: true });
    expect(liveOverStopped).toMatchObject({ label: "Stopped · Stopped by you", liveHumanStop: true, code: "stopped" });
    expect(liveOverStopped.caveat).toContain("live session");
    expect(liveOverStopped.caveat).toContain("after reload");
    expect(liveOverStopped.caveat).not.toMatch(/live copy|closed cause|bare Stopped/);
    expect(stopLabelOf("stopped")).toMatchObject({ label: "Stopped", liveHumanStop: false, caveat: null });
    // A specific closed code still wins over a live observation.
    expect(stopLabelOf("turn_budget", { liveHumanStop: true })).toMatchObject({ label: "Stopped · turn budget", liveHumanStop: false });
    expect(stopLabelOf("failed", { liveHumanStop: true })).toMatchObject({ label: "Failed", liveHumanStop: false });
    // Live observed human stop without a closed code.
    const live = stopLabelOf(null, { liveHumanStop: true });
    expect(live).toMatchObject({ label: "Stopped · Stopped by you", liveHumanStop: true, code: null });
    expect(live.caveat).toContain("after reload");
    // Exact legacy label only; free text never becomes a human stop or a closed code.
    expect(stopLabelOf(null, { statusLabel: "Stopped · turn budget" })).toMatchObject({
      label: "Stopped · turn budget",
      code: null,
      legacy: true,
      liveHumanStop: false,
    });
    expect(stopLabelOf(null, { statusLabel: "Stopped · Stopped by you" })).toMatchObject({
      label: "Stopped · Stopped by you",
      liveHumanStop: false,
      code: null,
      legacy: true,
    });
    expect(stopLabelOf(null, { statusLabel: "Stopped · Stopped by you" }).caveat).toContain("after reload");
    expect(stopLabelOf(null, { statusLabel: "Stopped because user asked" })).toMatchObject({ label: "Stopped", tone: "muted", liveHumanStop: false });
    expect(stopLabelOf(null, { statusLabel: "Failed: context overflow" })).toMatchObject({ label: "Failed", tone: "danger" });
    expect(stopLabelOf(null, { statusLabel: "Some free text" })).toMatchObject({ label: "Stopped", liveHumanStop: false, code: null });
    expect(stopLabelOf(null)).toMatchObject({ label: "Stopped", liveHumanStop: false, code: null });
  });
  it("exposes plain-English legend entries and goal-pause copy aligned with policy_read.rs", () => {
    expect(ACTIVITY_RUN_LEGEND_LABEL).toBe("Stop label legend");
    expect(ACTIVITY_RUN_LEGEND_HEADING).toBe("Stop labels and goal pause reasons");
    expect(ACTIVITY_RUN_LEGEND_ENTRIES.map((entry) => entry.label)).toEqual([
      "Stopped · turn budget",
      "Stopped · repeated failure",
      "Stopped · unacknowledged stall",
      "Stopped · write outcome unknown",
      "Stopped · stalled",
      "Restart interrupted",
      "Failed",
      "Goal paused",
    ]);
    expect(ACTIVITY_RUN_LEGEND_INTRO).toContain("Stopped · Stopped by you");
    // The goal stays Active only while it is actually active; it can be paused or stopped separately.
    const turnBudget = ACTIVITY_RUN_LEGEND_ENTRIES.find((entry) => entry.label === "Stopped · turn budget");
    expect(turnBudget?.note).toContain("goal stays Active unless paused or stopped separately");
    expect(ACTIVITY_RUN_LEGEND_ENTRIES.find((entry) => entry.label === "Restart interrupted")?.note).toContain("automatic resume is paused");
    expect(ACTIVITY_RUN_LEGEND_ENTRIES.find((entry) => entry.label === "Failed")?.note).toContain("no automatic retry or replacement");
    // Must list the shipped goal pause labels from policy_read.rs and never claim deferred ones are shipped.
    for (const shippedLabel of [
      "Wake ceiling reached",
      "No progress after corrective turn",
      "Invalid plan",
      "Attempt budget exhausted",
      "Stale wait",
      "Missing wake condition",
    ]) {
      expect(ACTIVITY_RUN_LEGEND_GOAL).toContain(shippedLabel);
    }
    expect(ACTIVITY_RUN_LEGEND_GOAL).not.toMatch(/paused_for_owner|retry_exhausted|Partial \/ deferred/);
  });
  it("builds continue copy per surface with an explicit new window and no silent re-run", () => {
    const c = continueCopy("U2", 20);
    expect(c.label).toBe("Continue U2");
    expect(c.runLimit).toBe("Continue U2 resets this task’s turn counter and gives another 20-turn window explicitly. If it reaches the turn limit again, it pauses for you.");
    expect(c.fallback).toBe("Continue U2 resets this task’s turn counter and starts another 20-turn window explicitly; the goal stays Active; no automatic replacement attempt is started; the saved policy stays preserved.");
    expect(continueCopy("U2", 20, { savedVersion: 2 }).fallback).toContain("the saved policy stays version 2.");
    expect(continueCopy("U2", 20, { savedVersion: 3 }).fallback).toContain("the saved policy stays version 3.");
    expect(continueCopy("U2", 20, { goalActive: false, savedVersion: 3 }).fallback).not.toContain("goal stays Active");
    expect(continueCopy("U2", 20, { goalActive: false }).explicit).not.toContain("goal stays Active");
    expect(c.explicit).toBe("Continue U2 resets this task’s turn counter and starts another 20-turn window explicitly; the goal stays Active.");
    expect(c.direct).toBe("Continue U2 resumes the same eligible session explicitly; one-shot children stay read-only.");
    expect(c.todo).toBe("Continue U2 resets this task’s turn counter; explicit new window.");
    expect(c.noSilent).toBe("No silent re-run. The goal stays Active.");
    expect(c.savedLimit).toBe("The saved turn limit (20 turns) is preserved.");
    // Unknown budget never fabricates a 20-turn window.
    expect(continueCopy("U2", null).explicit).not.toContain("20-turn");
    expect(continueCopy("U2", null).explicit).toContain("another turn window");
    expect(continueCopy("U2", null).savedLimit).toBeNull();
    expect(continueCopy("U2", null).runLimit).toContain("gives another turn window explicitly");
  });
  it("builds the limit-paused and fallback run-card copy", () => {
    const finite = runLimitView({ targetName: "Builder", turnBudget: 20, turnsUsed: 20 });
    expect(finite).toMatchObject({
      pauseChip: "Paused",
      stopChip: "Stopped · turn budget",
      policyChip: "Finite · 20 turns",
      body: "Builder reached the 20-turn budget for this task.",
      fallback: false,
    });
    expect(finite.turns.label).toBe("Turns 20 of 20");
    expect(finite.noSilent).toContain("No silent re-run. The goal stays Active.");
    expect(finite.noSilent).toContain("The saved turn limit (20 turns) is preserved.");
    expect(finite.noSilent).toContain("Continue Builder resets this task’s turn counter");
    expect(finite.continueCopy).toBe(continueCopy("Builder", 20).runLimit);
    const fallback = runLimitView({ targetName: "Builder", turnBudget: 20, turnsUsed: 20, fallback: true, savedVersion: 2 });
    expect(fallback).toMatchObject({
      policyChip: "Finite fallback · 20 turns",
      body: "Paused at the 20-turn budget while running as Finite fallback.",
      fallback: true,
    });
    expect(fallback.noSilent).toBe("Stop and Continue stay usable. Continue Builder resets this task’s turn counter and starts another 20-turn window explicitly; the goal stays Active; no automatic replacement attempt is started; the saved policy stays version 2.");
    const fallbackV3 = runLimitView({ targetName: "Builder", turnBudget: 20, turnsUsed: 20, fallback: true, savedVersion: 3 });
    expect(fallbackV3.noSilent).toContain("the saved policy stays version 3.");
    expect(fallbackV3.noSilent).not.toContain("version 2");
    expect(fallback.continueCopy).toBe(continueCopy("Builder", 20, { savedVersion: 2 }).fallback);
    // A non-goal Team thread keeps the limit copy without claiming a goal stays Active.
    const noGoal = runLimitView({ targetName: "Builder", turnBudget: 20, turnsUsed: 20, goalActive: false });
    expect(noGoal.noSilent).toContain("No silent re-run.");
    expect(noGoal.noSilent).toContain("The saved turn limit (20 turns) is preserved.");
    expect(noGoal.noSilent).not.toContain("goal stays Active");
    const noGoalFallback = runLimitView({ targetName: "Builder", turnBudget: 20, turnsUsed: 20, fallback: true, savedVersion: 2, goalActive: false });
    expect(noGoalFallback.noSilent).toContain("Stop and Continue stay usable.");
    expect(noGoalFallback.noSilent).not.toContain("goal stays Active");
  });
  it("keeps the goal summary authoritative and only emits a code chip when P0 supplies one", () => {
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
    expect(freeText.codeLabel).toBeNull();
    // Free text alone never invents a closed code or a human stop.
    const freeHuman = goalPauseView({ state: "paused", summary: "Stopped by you: review first" }, null);
    expect(freeHuman).toMatchObject({ pauseCode: null, stopCode: null, codeLabel: null, stopIsHuman: false });
    const coded = goalPauseView(goal, { state: "paused", pause_code: "wake_ceiling_reached", stop_code: null });
    expect(coded).toMatchObject({ pauseCode: "wake_ceiling_reached", codeLabel: "Wake ceiling reached", resumeAllowed: true });
    const stopped = goalPauseView({ state: "stopped", summary: "Stopped by you." }, { state: "stopped", pause_code: null, stop_code: "stopped_by_you" });
    expect(stopped).toMatchObject({ state: "stopped", stopIsHuman: true, resumeAllowed: false, codeLabel: "Stopped · Stopped by you" });
    // paused_for_owner / retry_exhausted are currently not emitted; no fabricated chip.
    const deferred = goalPauseView({ state: "paused", summary: "Paused for owner." }, { state: "paused", pause_code: null, stop_code: null });
    expect(deferred).toMatchObject({ pauseCode: null, codeLabel: null });
    // Goal_status.state wins over CrewGoal.state; summary still comes from the goal.
    expect(goalPauseView(goal, { state: "active", pause_code: null, stop_code: null })).toMatchObject({ state: "active", resumeAllowed: false });
    expect(goalPauseView(null, null)).toMatchObject({ state: "unknown", pauseReason: null, resumeAllowed: false });
  });
  it("extracts only an active plan item as the current step; pending is Unknown", () => {
    expect(currentStepOf([{ text: "Pending only", status: "pending" }])).toBe("Unknown");
    expect(currentStepOf([{ text: "Done", status: "completed" }])).toBe("Unknown");
    expect(currentStepOf([{ text: "Done", status: "completed" }, { text: "Doing", status: "in_progress" }])).toBe("Doing");
    expect(currentStepOf([{ text: "Working", status: "active" }])).toBe("Working");
    expect(currentStepOf([])).toBe("Unknown");
    expect(currentStepOf(null)).toBe("Unknown");
  });
  it("confirms a stop only for a continuous policy", () => {
    expect(shouldConfirmStop(finitePolicy({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 } }))).toBe(true);
    expect(shouldConfirmStop(finitePolicy())).toBe(false);
    expect(shouldConfirmStop(finitePolicy({ fallback: true, saved_policy: { mode: "finite", version: 2 } }))).toBe(false);
    expect(shouldConfirmStop(null)).toBe(false);
  });
  it("maps a cancelled run's closed/live human-stop input for the cancelled row", () => {
    expect(cancelledRunStopView({ goalStatus: { state: "stopped", pause_code: null, stop_code: "stopped_by_you" }, liveBotIds: [] })).toEqual({ liveHumanStop: false, stopCode: "stopped_by_you" });
    expect(cancelledRunStopView({ goalStatus: { state: "cancelled", pause_code: null, stop_code: "stopped" }, liveBotIds: [] })).toEqual({ liveHumanStop: false, stopCode: "stopped" });
    expect(cancelledRunStopView({ goalStatus: null, liveBotIds: ["build"] })).toEqual({ liveHumanStop: true, stopCode: null });
    // After reload the live list is empty; a null/other closed code stays generic.
    expect(cancelledRunStopView({ goalStatus: null, liveBotIds: [] })).toEqual({ liveHumanStop: false, stopCode: null });
  });
  it("never emits forbidden internal jargon in continuityCopy exports", () => {
    const forbidden = [
      "design-ahead read projection",
      "SessionWorker",
      "task_turns_used",
      "not joined in this slice",
      "disjoint; zero counts",
      "turns_used + step_count",
      "live copy",
      "closed cause",
      "bare Stopped",
    ];
    const samples = [
      ACTIVITY_RUN_LEGEND_LABEL,
      ACTIVITY_RUN_LEGEND_HEADING,
      ACTIVITY_RUN_LEGEND_INTRO,
      ACTIVITY_RUN_LEGEND_GOAL,
      ...ACTIVITY_RUN_LEGEND_ENTRIES.flatMap((entry) => [entry.label, entry.note]),
      CONTINUE_RESUME_COPY,
      STOP_RELOAD_CAVEAT,
      STOP_RELOAD_LIVE_CAVEAT,
      stopLabelOf("stopped", { liveHumanStop: true }).caveat ?? "",
      stopLabelOf(null, { liveHumanStop: true }).caveat ?? "",
      policyView(finitePolicy()).chip,
      policyView(finitePolicy()).policyLine,
      policyView(finitePolicy({ fallback: true, saved_policy: { mode: "finite", version: 2 } })).fallbackAlert?.body ?? "",
      turnWindowView({ turnsUsed: 20, turnBudget: 20 }).label,
      turnWindowView({ turnsUsed: 20, turnBudget: 20 }).note ?? "",
      continueCopy("Builder", 20).runLimit,
      continueCopy("Builder", 20).fallback,
      continueCopy("Builder", 20).explicit,
      continueCopy("Builder", 20).todo,
      runLimitView({ targetName: "Builder", turnBudget: 20, turnsUsed: 20, fallback: true, savedVersion: 2 }).noSilent,
    ];
    const joined = samples.join("\n");
    for (const phrase of forbidden) {
      expect(joined).not.toContain(phrase);
    }
  });
});
