// @vitest-environment node
import { expect, it } from "vitest";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanStep as Step } from "../../../generated/SessionPlanStep";
import { mergePlan } from "./planMerge";

const a: Step = { id: "a", title: "Inspect", completed: false };
const b: Step = { id: "b", title: "Verify", completed: false };
const c: Step = { id: "c", title: "Publish", completed: false };
const base: SessionPlan = { id: "plan", title: "Release", constraints: "Private", markdown: "Notes", steps: [a, b] };
const withSteps = (...steps: Step[]): SessionPlan => ({ ...base, steps });

it("combines independent fields and steps, preserving latest order and appending local additions", () => {
  const draft = { ...withSteps(c, { ...a, completed: true }, b), title: "Ship", markdown: "" };
  const latest = { ...withSteps({ ...b, title: "Verify output" }, a), constraints: "Local only" };
  const before = JSON.stringify([base, draft, latest]);
  expect(mergePlan(base, draft, latest)).toEqual({
    plan: { ...draft, constraints: "Local only", steps: [latest.steps[0], draft.steps[1], c] },
    conflicts: [], problem: null,
  });
  expect(JSON.stringify([base, draft, latest])).toBe(before);
});

it("retains all conflict choices for review and defaults each unresolved field to latest", () => {
  const draft = { ...base, title: "Draft", markdown: "", constraints: "Never publish" };
  const latest = { ...base, title: "Current", markdown: "More", constraints: "" };
  const preview = mergePlan(base, draft, latest);
  expect(preview.plan).toEqual(latest);
  expect(preview.conflicts.map((item) => item.label)).toEqual(["Title", "Markdown", "Constraints"]);
  const selected = mergePlan(base, draft, latest, { title: "draft", markdown: "latest", constraints: "draft" });
  expect(selected.conflicts).toEqual(preview.conflicts);
  expect(selected.plan).toEqual({ ...draft, markdown: "More" });
  expect(selected.problem).toBeNull();
});

it("never applies completion to a different requirement or a new prerequisite", () => {
  const done = { ...b, completed: true };
  const changed = { ...b, title: "Run tests", depends_on: ["a"] };
  const draft = withSteps(a, done);
  const latest = withSteps(a, changed);
  const preview = mergePlan(base, draft, latest);
  expect(preview.plan).toEqual(latest);
  expect(preview.conflicts).toEqual([{ key: "step:b", label: "Step · Verify",
    draft: "Verify\nCompleted\nNo prerequisites", latest: "Run tests\nOpen\nRequires 1. Inspect" }]);
  const selected = mergePlan(base, draft, latest, { "step:b": "draft" });
  expect(selected.plan.steps[1]).toEqual({ ...done, depends_on: [] });
  expect(selected.problem).toBeNull();
});

it("distinguishes omission from clearing edges, including a concurrent clear", () => {
  const linked = withSteps(a, { ...b, depends_on: ["a"] });
  const cleared = withSteps(a, { ...b, depends_on: [] });
  expect(mergePlan(linked, base, cleared)).toEqual({ plan: cleared, conflicts: [], problem: null });
  expect(mergePlan(linked, cleared, linked).plan).toEqual(cleared);
  const rename = withSteps(a, { ...b, title: "Compare" });
  expect(mergePlan(linked, rename, linked).plan.steps[1]?.depends_on).toEqual(["a"]);
  const conflict = mergePlan(linked, rename, cleared);
  expect(conflict.conflicts).toHaveLength(1);
  expect(conflict.plan).toEqual(cleared);
});

it("accepts identical edits and additions once, even if prerequisite order differs", () => {
  const first = withSteps(a, b, { ...c, depends_on: ["a", "b"] });
  const second = withSteps(a, b, { ...c, depends_on: ["b", "a"] });
  expect(mergePlan(base, first, second)).toEqual({ plan: second, conflicts: [], problem: null });
  const different = withSteps(a, b, { ...c, title: "Deploy" });
  expect(mergePlan(base, first, different).conflicts[0]?.key).toBe("step:c");
});

it("accepts independent deletions and asks about concurrent edits in either direction", () => {
  expect(mergePlan(base, withSteps(a), withSteps(b)).plan.steps).toEqual([]);
  const renamed = withSteps({ ...a, title: "Review" }, b);
  for (const [draft, latest] of [[renamed, withSteps(b)], [withSteps(b), renamed]] as const) {
    const preview = mergePlan(base, draft, latest);
    expect(preview.plan).toEqual(latest);
    expect(preview.conflicts[0]).toMatchObject({ key: "step:a" });
    expect([preview.conflicts[0]?.draft, preview.conflicts[0]?.latest]).toContain("Removed");
    const selected = mergePlan(base, draft, latest, { "step:a": "draft" });
    expect(selected.plan.steps).toEqual(draft === renamed ? [b, renamed.steps[0]] : [b]);
  }
});

it("blocks combined cycles, missing prerequisites and reopened requirements", () => {
  const first = withSteps({ ...a, depends_on: ["b"] }, b);
  const second = withSteps(a, { ...b, depends_on: ["a"] });
  expect(mergePlan(base, first, second).problem).toMatch(/prerequisites/);
  expect(mergePlan(base, withSteps(b), second).problem).toMatch(/prerequisites/);
  const done = { ...a, completed: true };
  const linked = { ...b, depends_on: ["a"] };
  expect(mergePlan(withSteps(done, linked), withSteps(a, linked),
    withSteps(done, { ...linked, completed: true })).problem).toMatch(/prerequisites/);
});

it("rejects unsafe identities and combined size limits without trimming the preview", () => {
  expect(mergePlan(base, base, { ...base, id: "other" }).problem).toBeTruthy();
  expect(mergePlan(base, withSteps(a, a), base).problem).toBeTruthy();
  expect(mergePlan(base, { ...base, title: " " }, base).problem).toBeTruthy();
  expect(mergePlan(base, { ...base, constraints: "é".repeat(1025) }, base).problem).toBeTruthy();
  const steps = Array.from({ length: 99 }, (_, i) => ({ ...a, id: String(i) }));
  const combined = mergePlan(withSteps(...steps), withSteps(...steps, a), withSteps(...steps, b));
  expect(combined.plan.steps).toHaveLength(101);
  expect(combined.problem).toMatch(/100/);
});

it("does not transfer a new completion across changed direct or transitive prerequisites", () => {
  const first = { ...a, completed: true };
  const middle = { ...b, completed: true, depends_on: [first.id] };
  const final = { ...c, depends_on: [middle.id] };
  const initial = withSteps(first, middle, final);
  const finished = withSteps(first, middle, { ...final, completed: true });
  const revised = withSteps({ ...first, title: "Inspect again" }, middle, final);
  const direct = withSteps(first, { ...middle, title: "Verify again" }, final);
  for (const changed of [revised, direct]) {
    expect(mergePlan(initial, finished, changed).problem).toMatch(/Publish.*Reopen/);
    expect(mergePlan(initial, changed, finished).problem).toMatch(/Publish.*Reopen/);
  }
  expect(mergePlan(initial, finished, { ...initial, title: "Renamed" }).problem).toBeNull();
  expect(mergePlan(initial, finished, withSteps(...revised.steps.slice(0, 2), { ...final, completed: true })).problem).toBeNull();
});

it("compares private notes and checks as part of the same requirement, including explicit clears", () => {
  const recorded = { ...a, acceptance: "Header is stable", evidence: "My local notes" };
  const current = withSteps(recorded, b);
  const updated = withSteps({ ...recorded, evidence: "Latest notes" }, b);
  const mine = withSteps({ ...a, acceptance: "", evidence: "" }, b);
  expect(mergePlan(current, base, updated).plan).toEqual(updated);
  const review = mergePlan(current, mine, updated, { "step:a": "draft" });
  expect(review.conflicts[0]?.latest).toContain("Acceptance check · Header is stable");
  expect(review.conflicts[0]?.latest).toContain("Evidence note · Latest notes");
  expect(review.plan.steps[0]).toEqual(mine.steps[0]);
  const rename = withSteps({ ...a, title: "Inspect more" }, b);
  const added = mergePlan(base, rename, current, { "step:a": "draft" });
  expect(added.plan.steps[0]).toMatchObject({ acceptance: "", evidence: "" });
});

it("prevents carrying completed work across a revised check unless the note changes", () => {
  const done = { ...a, completed: true, acceptance: "CSV opens", evidence: "Local copy" };
  const current = withSteps(done, b);
  const revised = { ...done, acceptance: "CSV opens in Numbers" };
  expect(mergePlan(current, withSteps(revised, b), current).problem).toMatch(/fresh evidence/);
  expect(mergePlan(current, withSteps({ ...revised, evidence: "Opened in Numbers" }, b), current).problem).toBeNull();
  expect(mergePlan(current, withSteps({ ...revised, completed: false }, b), current).problem).toBeNull();
});
