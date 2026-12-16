// @vitest-environment node
import { expect, it } from "vitest";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { carryDependencies, cycleCandidates, ready, validDependencies } from "../../../lib/sessionPlanSteps";
import { forkMarkdown, freshForkSteps, parseFork } from "./planForkFormat";
import { encodeDraft, parseDraft, reconcileDraft } from "../session/sessionDraftFile";
import { sessionPlanMarkdown } from "./sessionPlanMarkdown";

const first = { id: "private-start", title: "Start", completed: false };
const middle = { id: "private-check", title: "Check", completed: false, depends_on: [first.id] };
const last = { id: "private-finish", title: "Finish", completed: false, depends_on: [middle.id] };
const plan: SessionPlan = { id: "plan", title: "Run", constraints: "", markdown: "", steps: [last, middle, first] };
const scope = { origin: "https://example.org", projectId: "app", threadId: "source" };

it("finds the first actionable step in a reverse-ordered checklist and blocks transitive cycles", () => {
  expect(validDependencies(plan.steps)).toBe(true);
  expect(plan.steps.find((step) => ready(plan.steps, step))).toEqual(first);
  expect(cycleCandidates(plan.steps, first.id)).toContain(last.id);
  expect(validDependencies([last, middle, { ...first, depends_on: [last.id] }])).toBe(false);
  expect(validDependencies([last, first])).toBe(false);
  expect(validDependencies([first, { ...middle, completed: true }])).toBe(false);
  expect(validDependencies([first, { ...middle, depends_on: [first.id, first.id] }])).toBe(false);
  expect(validDependencies([{ ...first, depends_on: [first.id] }])).toBe(false);
});

it("preserves omitted legacy prerequisites and honors intentional removal", () => {
  const older = { id: middle.id, title: "Review", completed: false };
  expect(carryDependencies(plan.steps, [older])[0]?.depends_on).toEqual([first.id]);
  expect(carryDependencies(plan.steps, [{ ...older, depends_on: [] }])[0]?.depends_on).toEqual([]);
});

it("transfers private draft edges, rejects invalid graphs and keeps current links on stale import", () => {
  const json = encodeDraft(scope, 1, plan);
  expect(parseDraft(json, scope, { plan, revision: 1 }).plan).toEqual(plan);
  const malformed = JSON.parse(json);
  malformed.plan.steps[2].depends_on = [last.id];
  expect(() => parseDraft(JSON.stringify(malformed), scope, { plan, revision: 1 })).toThrow(/valid Orbyn session draft JSON file/);
  const current = { revision: 2, plan: { ...plan, steps: [{ ...last, depends_on: [first.id] }, middle, first] } };
  expect(reconcileDraft(current, parseDraft(json, scope, current), false).plan).toEqual(current.plan);
});

it("uses visible positions in Markdown and remaps all fork links to new IDs", () => {
  expect(sessionPlanMarkdown(plan, 2)).toContain("Prerequisites: step 2");
  const text = forkMarkdown("source", plan, 2);
  expect(text).not.toContain("private-");
  const imported = freshForkSteps(parseFork(text)!.steps);
  expect(imported[0]?.depends_on).toEqual([imported[1]?.id]);
  expect(imported[1]?.depends_on).toEqual([imported[2]?.id]);
  expect(imported.every((step) => !step.completed && !step.id.startsWith("private-"))).toBe(true);
  expect(validDependencies(imported)).toBe(true);
  expect(parseFork(text.replace("      2", "      1"))).toBeNull();
});
