// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { PageDetail } from "../../../generated/PageDetail";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import { cleanText, runPageModel } from "./runExport";
import { pageEvidence } from "./pageEvidence";

const lines = (page: PageDetail | null | undefined) => pageEvidence(page, cleanText);

describe("what a page check observed, as lines", () => {
  it("says how a preview answered, its console errors and the first of them", () => {
    expect(lines({ kind: "preview", status: 200, console_errors: 2, first_errors: ["Uncaught TypeError: x is undefined", "Failed to load resource: 404", "third", "fourth"], truncated: false }))
      .toEqual(["The page answered 200.", "2 console errors.", "Console: Uncaught TypeError: x is undefined", "Console: Failed to load resource: 404", "Console: third"]);
    expect(lines({ kind: "preview", console_errors: 0, first_errors: [], truncated: false })).toEqual(["No console errors."]);
    expect(lines({ kind: "preview", status: 200, console_errors: 1, first_errors: [], truncated: true })).toEqual(["The page answered 200.", "1 console error.", "The service cut this list to fit."]);
  });

  it("counts accessibility violations by impact and names the rules", () => {
    expect(lines({ kind: "accessibility", violations: 3, minor: 0, moderate: 1, serious: 1, critical: 1, rules: ["color-contrast", "image-alt"], truncated: false }))
      .toEqual(["3 violations.", "Critical 1 · Serious 1 · Moderate 1", "Rules: color-contrast, image-alt"]);
    expect(lines({ kind: "accessibility", violations: 0, minor: 0, moderate: 0, serious: 0, critical: 0, rules: [], truncated: false })).toEqual(["No violations."]);
  });

  it("puts a performance measure beside its limit with the unit", () => {
    expect(lines({ kind: "performance", metric: "largest-contentful-paint", measured: 3180, limit: 2500, unit: "ms", truncated: false }))
      .toEqual(["largest-contentful-paint: 3,180 ms against a limit of 2,500 ms."]);
  });

  it("puts the differing pixels of a visual compare beside the limit", () => {
    expect(lines({ kind: "visual", differing_pixels: 4200, total_pixels: 1024000, limit_ppm: 1000, truncated: false }))
      .toEqual(["4,200 of 1,024,000 pixels differ.", "The limit is 1,000 per million pixels."]);
  });

  it("draws nothing without detail, for an unknown kind, or from numbers that are not whole", () => {
    expect(lines(null)).toEqual([]);
    expect(lines(undefined)).toEqual([]);
    expect(lines({ kind: "other" } as unknown as PageDetail)).toEqual([]);
    expect(lines({ kind: "performance", metric: "lcp", measured: -1, limit: 2.5, unit: "ms", truncated: false })).toEqual([]);
  });

  it("cleans the console text again: control characters, key-shaped words and long lines", () => {
    const [, line] = lines({ kind: "preview", console_errors: 1, first_errors: [`bad\u0007 sk-${"a".repeat(30)} ${"x".repeat(400)}`], truncated: false });
    expect(line).not.toContain("\u0007");
    expect(line).not.toContain("sk-aaaa");
    expect(line!.length).toBeLessThanOrEqual(180);
  });

  it("formats finding.where using the validated safe-integer line number in runPageModel", () => {
    const detail: FlowTaskDetail = {
      crew: "app",
      row: {
        id: "t1",
        name: "Check lines",
        state: "completed",
        round: 1,
        updated_at: "2026-12-16T10:00:00Z",
        cells: [],
        waiting_on: null,
        engine: null,
      },
      brief: { purpose: "Verify line sanitization", files: [], budget_turns: 1, budget_minutes: 1 },
      route: null,
      findings: [
        { path: "src/app.ts", line: 1.5, claim: "non-int", lane: "correctness", round: 1, severity: "low", check: "confirmed", status: "open", blocks: false },
        { path: "src/inf.ts", line: Number.POSITIVE_INFINITY, claim: "inf", lane: "correctness", round: 1, severity: "low", check: "confirmed", status: "open", blocks: false },
      ],
      gates: [],
      merge: null,
    } as unknown as FlowTaskDetail;
    const model = runPageModel(detail, "2026-12-16T10:05:00Z");
    expect(model.findings[0]).toMatchObject({ line: 0, where: "src/app.ts" });
    expect(model.findings[1]).toMatchObject({ line: 0, where: "src/inf.ts" });
  });
});
