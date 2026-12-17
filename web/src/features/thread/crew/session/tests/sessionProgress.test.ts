import { describe, expect, it } from "vitest";
import {
  durableProgressCopy,
  durableProgressSummary,
  sessionCacheHitLabel,
  sessionDurableProgressOf,
  sessionEffortLabel,
  sessionSpeedLabel,
  sessionStatsOf,
  sessionStatsRows,
} from "../progress/sessionProgress";

const progress = (over: Record<string, unknown> = {}) => ({
  at: "2026-12-16T10:58:00Z", source: "crew.task.restart_stopped", state: "needs_person", attempts: 2,
  last_event_at: "2026-12-16T10:58:00Z", summary: "12 of 20 audit rows written", checkpoint: null, reason: "already_resumed", unknown_writes: null, ...over,
});
const stats = (over: Record<string, unknown> = {}) => ({
  turns: 6, steps_completed: 4, cache_hit_percent: 85.87, cache_read_tokens: 1000, cache_write_tokens: 100,
  tokens_per_second: 65, effective_model: "claude-sonnet-4.5", effective_effort: "medium", measured_zero: false, unknown: false, ...over,
});

describe("S10 durable progress copy", () => {
  it("reads a persisted record only when at/source are present, with optional fields null when absent", () => {
    expect(sessionDurableProgressOf(null)).toBeNull();
    expect(sessionDurableProgressOf({ summary: "no audit row" })).toBeNull();
    expect(sessionDurableProgressOf({ at: "x", source: "other" })).toBeNull();
    const parsed = sessionDurableProgressOf(progress({ state: null, attempts: null, checkpoint: { state: "requested", requested_at: "2026-12-16T10:56:00Z" } }))!;
    expect(parsed).toMatchObject({ state: null, attempts: null, summary: "12 of 20 audit rows written", checkpoint: { state: "requested", requested_at: "2026-12-16T10:56:00Z" }, unknown_writes: null });
    expect(durableProgressSummary(parsed)).toBe("12 of 20 audit rows written");
  });

  it("renders the recorded summary with its audit clock, and never invents one when absent", () => {
    const copy = durableProgressCopy(sessionDurableProgressOf(progress())!);
    expect(copy.state).toBe("recorded");
    expect(copy.line).toMatch(/^Last durable progress: 12 of 20 audit rows written · recorded /);
    expect(copy.detail).toBeNull();
    const absent = durableProgressCopy(null);
    expect(absent).toEqual({
      state: "unknown",
      line: "Last durable progress: Unknown",
      detail: "No durable progress was recorded for this attempt; nothing is inferred.",
    });
    // A record with no worker report says how many attempts were recorded; it never invents a report.
    const noReport = durableProgressCopy(sessionDurableProgressOf(progress({ summary: null, attempts: 3 }))!);
    expect(noReport.state).toBe("unknown");
    expect(noReport.line).toBe("Last durable progress: 3 attempts recorded; no report yet");
    expect(noReport.detail).toBe("No durable progress report was recorded for this attempt; nothing is inferred.");
    expect(durableProgressSummary(sessionDurableProgressOf(progress({ summary: null }))!)).toBeNull();
    expect(durableProgressCopy(sessionDurableProgressOf(progress({ summary: "x".repeat(200) }))!).line).not.toContain("x".repeat(161));
  });
});

describe("S4 session stats", () => {
  it("formats recorded values honestly and labels the five agreed bars without a fabricated total", () => {
    const rows = sessionStatsRows(sessionStatsOf(stats()));
    expect(rows.map((row) => row.label)).toEqual(["Completed steps", "Cache hit", "Tokens/sec", "Effective model", "Effort"]);
    expect(rows.map((row) => row.value)).toEqual(["4", "85.87%", "~65 tok/s", "claude-sonnet-4.5", "Medium"]);
    expect(rows.every((row) => !row.unknown && row.detail === null)).toBe(true);
    // No steps_total exists in the read model: never render 'N of M'.
    expect(rows[0]!.value).toBe("4");
    expect(sessionCacheHitLabel(0)).toBe("0%");
    expect(sessionCacheHitLabel(60)).toBe("60%");
    expect(sessionCacheHitLabel(null)).toBe("Unknown");
    expect(sessionSpeedLabel(65)).toBe("~65 tok/s");
    expect(sessionSpeedLabel(4.5)).toBe("~4.5 tok/s");
    expect(sessionSpeedLabel(null)).toBe("Unknown");
    expect(sessionEffortLabel("medium")).toBe("Medium");
    expect(sessionEffortLabel("xhigh")).toBe("Extra high");
    expect(sessionEffortLabel("custom-level")).toBe("custom-level");
    expect(sessionEffortLabel(null)).toBe("Unknown");
  });

  it("absent or unknown stats are Unknown with honest detail; measured zero shows 0 only for counted values", () => {
    const absent = sessionStatsRows(null);
    expect(absent.map((row) => row.value)).toEqual(["Unknown", "Unknown", "Unknown", "Unknown", "Unknown"]);
    expect(absent.slice(0, 3).every((row) => row.detail === "not reported for this attempt")).toBe(true);
    expect(absent.slice(3).every((row) => row.detail === "not reported")).toBe(true);
    expect(absent.some((row) => /0|0%|~0/.test(row.value))).toBe(false);

    // measured_zero: known no-run thread -> steps are 0; cache/speed stay Unknown (never 0%).
    const zero = sessionStatsRows(sessionStatsOf(stats({ steps_completed: 0, cache_hit_percent: null, tokens_per_second: null, measured_zero: true, unknown: false })));
    expect(zero.find((row) => row.key === "steps")!.value).toBe("0");
    expect(zero.find((row) => row.key === "cache")!.value).toBe("Unknown");
    expect(zero.find((row) => row.key === "speed")!.value).toBe("Unknown");

    // unknown: runs but no billable rows -> usage values Unknown, never 0; recorded selection may still show.
    const unknown = sessionStatsRows(sessionStatsOf(stats({ turns: null, steps_completed: null, cache_hit_percent: null, tokens_per_second: null, measured_zero: false, unknown: true })));
    expect(unknown.map((row) => row.value)).toEqual(["Unknown", "Unknown", "Unknown", "claude-sonnet-4.5", "Medium"]);
    expect(unknown.some((row) => row.value === "0" || row.value === "0%" || row.value === "~0 tok/s")).toBe(false);
    const noSelection = sessionStatsRows(sessionStatsOf(stats({ steps_completed: null, cache_hit_percent: null, tokens_per_second: null, effective_model: null, effective_effort: null, unknown: true })));
    expect(noSelection.map((row) => row.value)).toEqual(["Unknown", "Unknown", "Unknown", "Unknown", "Unknown"]);
  });

  it("ignores malformed/out-of-range stats instead of coercing them to zero", () => {
    const parsed = sessionStatsOf({ steps_completed: -1, cache_hit_percent: 140, tokens_per_second: "fast", effective_model: "  ", effective_effort: null, measured_zero: false, unknown: false })!;
    expect(parsed.steps_completed).toBeNull();
    expect(parsed.cache_hit_percent).toBeNull();
    expect(parsed.tokens_per_second).toBeNull();
    expect(parsed.effective_model).toBeNull();
    expect(sessionStatsRows(parsed).map((row) => row.value)).toEqual(["Unknown", "Unknown", "Unknown", "Unknown", "Unknown"]);
    expect(sessionStatsOf("not an object")).toBeNull();
  });
});
