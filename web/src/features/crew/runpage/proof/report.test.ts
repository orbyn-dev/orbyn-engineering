// @vitest-environment node
import { describe, expect, it } from "vitest";
import { runPage, taskDetail } from "../fixture";
import { INCLUDE_ALL, runPageHtml, runPageMarkdown, runPageModel } from "../runExport";
import { reportForHead } from "../stale";

describe("local reports for a pull request revision", () => {
  const NOW = "2026-11-07T15:03:00Z";
  const head = "e7d03bb" + "1".repeat(33);
  const check = { duration_ms: 3000, proves: "Style.", commit: "e7d03bb" };
  it("keeps a failed current proof ahead of the historical pass in both local exports", () => {
    const proof = { head, outcome: "failed", at: NOW, checks: [
      { ...check, label: "recheck /Users/example/private", outcome: "fail", exit_code: 1 },
    ] };
    const model = reportForHead(runPageModel(taskDetail(), NOW, runPage({
      pull: { number: 142, branch: "b", commit: "a41c9e2", head: "a41c9e2", proof },
    })), head);
    for (const text of [runPageHtml(model), runPageMarkdown(model, 142)]) {
      expect(text).toContain("Checks failed on " + head);
      expect(text).toContain("a41c9e2");
      expect(text).toContain("recheck");
      expect(text).not.toMatch(/3 of 3 passed|example\/private/);
    }
  });

  it("labels stale checks even with the checks section omitted and a long prompt", () => {
    const model = reportForHead(runPageModel(taskDetail(), NOW, runPage({
      pull: { number: 142, branch: "b", commit: "a41c9e2", head: "a41c9e2" },
      prompt: { text: "x".repeat(4000), hidden: false, truncated: true },
    })), head);
    const include = { ...INCLUDE_ALL, checks: false };
    for (const text of [runPageHtml(model, include), runPageMarkdown(model, 142, false, include)]) {
      expect(text).toContain("Stale");
      expect(text).toContain(head);
      expect(text).toContain("a41c9e2");
      expect(text).not.toContain("3 of 3 passed");
    }
  });

  it.each([
    ["pass", "e7d03bb", "passed"],
    ["pass", "b41c9e2", "inconclusive"],
    ["skipped", "e7d03bb", "inconclusive"],
  ])("requires matching check evidence for %s on %s", (outcome, commit, expected) => {
    const proof = { head, outcome: "passed", at: NOW, checks: [{ ...check, label: "lint", outcome, commit }] };
    const model = reportForHead(runPageModel(taskDetail(), NOW, runPage({
      pull: { number: 142, head: "a41c9e2", proof },
    })), head);
    const verdict = "Checks " + expected + " on " + head;
    expect(runPageHtml(model)).toContain(verdict);
    expect(runPageMarkdown(model, 142)).toContain(verdict);
  });

  it.each(["stale", "failed", "inconclusive"])("keeps the original failure alert with %s evidence", (state) => {
    const detail = taskDetail();
    detail.row.state = "stopped";
    const proof = state === "stale" ? null : { head, outcome: state === "failed" ? "failed" : "passed", at: NOW, checks: [] };
    const model = reportForHead(runPageModel(detail, NOW, runPage({
      state: "stopped", pull: { number: 142, head: "a41c9e2", proof },
    })), head);
    expect(runPageHtml(model)).toContain('role="alert"');
    expect(runPageMarkdown(model, 142)).toContain("Run stopped");
  });

  it("does not infer a pass from the first fifty checks of a longer receipt", () => {
    const checks = Array.from({ length: 51 }, (_, index) => ({
      ...check, label: "lint", outcome: index === 50 ? "fail" : "pass",
    }));
    const proof = { head, outcome: "passed", at: NOW, checks };
    const model = reportForHead(runPageModel(taskDetail(), NOW, runPage({
      pull: { number: 142, head: "a41c9e2", proof },
    })), head);
    expect(runPageHtml(model)).toContain("Checks inconclusive");
    expect(runPageMarkdown(model, 142)).toContain("A list was cut at its cap.");
  });
});
