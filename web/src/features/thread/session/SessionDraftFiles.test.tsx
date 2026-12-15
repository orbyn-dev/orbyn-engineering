import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { saveTextFile } from "../../../lib/download";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";
import { SessionDraftFiles } from "./SessionDraftFiles";
import { encodeDraft, parseDraft, readDraft, reconcileDraft } from "./sessionDraftFile";

vi.mock("../../../lib/download", () => ({ saveTextFile: vi.fn() }));
const path = "/api/threads/t-done/session-plan";
const scope = { origin: window.location.origin, threadId: "t-done", projectId: "p-app" };
const step = { id: "step-1", title: "Check dates", completed: false };
const plan = { id: "p1", title: "Plan", markdown: "Private notes", constraints: "Private constraints", steps: [step] };
const saved = { revision: 2, plan };
const encode = (next = plan) => encodeDraft(scope, 1, next);
const file = (json: string) => new File([json], "draft.json", { type: "application/json" });
const button = (name: string) => screen.getByRole("button", { name });
let api: ReturnType<typeof installMockFetch>;

beforeEach(() => {
  api = installMockFetch();
  useWorkspace.setState({ threads: Object.fromEntries(api.threads.map((thread) => [thread.id, thread])) });
  vi.mocked(saveTextFile).mockReset();
});
afterEach(() => { vi.unstubAllGlobals(); });

it("strictly scopes draft files to the service, project, session, plan and applicable revision", () => {
  for (const key of ["origin", "projectId", "threadId"] as const) {
    expect(() => parseDraft(encode(), { ...scope, [key]: "other" }, saved)).toThrow(/different session or plan/);
  }
  expect(() => parseDraft(encode(), scope, { ...saved, plan: { ...plan, id: "different" } })).toThrow(/different session or plan/);
  expect(() => parseDraft(encode(), scope, { revision: 2, plan: null })).toThrow(/different session or plan/);
  expect(() => parseDraft(encodeDraft(scope, 3, plan), scope, saved)).toThrow(/revision is unavailable/);
  expect(() => parseDraft(encodeDraft(scope, 0, { ...plan, id: "" }), scope, { revision: 2, plan: null })).toThrow(/different session/);
});

it("rejects unknown fields, duplicate IDs, bad types, malformed UTF-8 and files outside the size limits", async () => {
  const valid = JSON.parse(encode());
  for (const changed of [
    { ...valid, version: 2 }, { ...valid, token: "extra" }, { ...valid, revision: 1.1 },
    ...[{ steps: [step, step] }, { steps: [{ ...step, id: "" }] }, { steps: [{ ...step, completed: 1 }] },
      { steps: [{ ...step, extra: true }] }, { steps: null }, { title: "x".repeat(201) },
      { markdown: "é".repeat(32769) }, { constraints: "x".repeat(2049) }, { extra: true }, { title: "\ud800" },
    ].map((fields) => ({ ...valid, plan: { ...plan, ...fields } })),
  ]) expect(() => parseDraft(JSON.stringify(changed), scope, saved)).toThrow(/valid Orbyn session draft JSON file/);
  await expect(readDraft(file("x".repeat(1024 * 1024 + 1)))).rejects.toThrow(/1 MiB/);
  await expect(readDraft(new File([new Uint8Array([255])], "bad.json"))).rejects.toThrow(/UTF-8/);
  await expect(readDraft(new File([encode()], "wrong.md"))).rejects.toThrow(/JSON/);
});

it("keeps newer progress and steps and only restores draft-only IDs as open after opt-in", () => {
  const removed = { id: "removed", title: "Old check", completed: true };
  const newer = { id: "new", title: "New check", completed: true };
  const current = { revision: 2, plan: { ...plan, steps: [{ ...step, completed: true }, newer] } };
  const old = parseDraft(encode({ ...plan, steps: [{ ...step, title: "A different requirement" }, removed] }), scope, current);
  expect(reconcileDraft(current, old, false)).toEqual({ plan: current.plan, extra: [removed] });
  expect(reconcileDraft(current, old, true).plan.steps).toEqual([...current.plan.steps, { ...removed, completed: false }]);
});

it("leaves reopened steps open when a stale file marks them complete", () => {
  const old = parseDraft(encode({ ...plan, steps: [{ ...step, completed: true }] }), scope, saved);
  expect(reconcileDraft(saved, old, false).plan.steps).toEqual([step]);
});

it("round-trips optional owner_bot and status and normalizes completed extra steps on reconcile", () => {
  const botStep = { id: "bot-1", title: "Run build", completed: true, owner_bot: "builder", status: "completed" };
  const activeStep = { ...step, owner_bot: "reviewer", status: "in_progress" };
  const withMeta = { ...plan, steps: [activeStep, botStep] };
  const json = encodeDraft(scope, 1, withMeta);
  const parsed = parseDraft(json, scope, { revision: 2, plan: { ...plan, steps: [activeStep] } });
  expect(parsed.plan.steps).toEqual([activeStep, botStep]);
  const reconciled = reconcileDraft({ revision: 2, plan: { ...plan, steps: [activeStep] } }, parsed, true);
  expect(reconciled.plan.steps).toEqual([
    activeStep,
    { id: "bot-1", title: "Run build", completed: false, owner_bot: "builder", status: "pending" },
  ]);
  expect(() => parseDraft(JSON.stringify({
    ...JSON.parse(json),
    plan: { ...withMeta, steps: [{ ...activeStep, status: "unknown" }] },
  }), scope, saved)).toThrow(/valid Orbyn session draft JSON file/);
});

it("saves and reopens an unfinished draft locally, preserving IDs and current edits on Cancel", async () => {
  const user = userEvent.setup();
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await screen.findByRole("button", { name: "Attach plan" }));
  await user.click(button("Add step"));
  await user.click(screen.getByLabelText("Complete step 1"));
  expect(button("Use as session plan")).toBeDisabled();
  expect(screen.getByText(/contains plaintext/)).toBeVisible();
  expect(saveTextFile).not.toHaveBeenCalled();
  const reads = vi.mocked(fetch).mock.calls.length;
  await user.click(button("Save draft file"));
  const content = vi.mocked(saveTextFile).mock.calls[0]![1];
  const copy = JSON.parse(content);
  expect(copy).toMatchObject({ ...scope, revision: 0, plan: { id: "", title: "", steps: [{ id: expect.any(String), title: "", completed: true }] } });
  const title = screen.getByLabelText("Title");
  await user.type(title, "Unsaved edit");
  const pick = screen.getByLabelText("Local draft file");
  await user.upload(pick, file(content));
  const dialog = await screen.findByRole("dialog", { name: "Review draft file" });
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(title).toHaveValue("Unsaved edit");
  await user.upload(pick, file(content));
  await user.click(await screen.findByRole("button", { name: "Replace editor contents" }));
  expect(title).toHaveValue("");
  await user.click(button("Save draft file"));
  expect(vi.mocked(saveTextFile).mock.calls[1]![1]).toBe(content);
  expect(vi.mocked(fetch).mock.calls).toHaveLength(reads);
});

it("eng2-plan-draft: replacement stays in the editor and ordinary revision conflict checks still apply", async () => {
  api.reset("invoice-plan");
  const user = userEvent.setup();
  const current = api.handle("GET", path).body as SessionPlanState;
  const earlier = (api.handle("GET", path + "/history").body as SessionPlanState[])[1]!;
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await screen.findByRole("button", { name: "Revise plan" }));
  await user.upload(screen.getByLabelText("Local draft file"), file(encodeDraft(scope, 1, earlier.plan!)));
  expect(await screen.findByText("This draft is based on revision 1. The saved plan is at revision 2.")).toBeVisible();
  await user.click(button("Replace editor contents"));
  expect(screen.getByLabelText("Complete step 1")).toBeChecked();
  expect(screen.getByLabelText("Step 3")).toHaveValue("Verify the download");
  expect(api.handle("GET", path).body).toEqual(current);
  api.handle("POST", path, { expected_revision: current.revision, plan: { ...current.plan!, title: "Concurrent change" } });
  await user.click(button("Save revision"));
  expect(await screen.findByRole("dialog", { name: "Plan changed" })).toBeVisible();
  expect(api.handle("GET", path).body).toMatchObject({ revision: 3, plan: { title: "Concurrent change" } });
});

it("requires a plaintext review for private notes and shows them before replacing the editor", async () => {
  const user = userEvent.setup();
  const evidence = "Only on this device";
  const draft = { ...plan, steps: [{ ...step, acceptance: "Both dates match", evidence }] };
  const onChange = vi.fn();
  render(<SessionDraftFiles threadId="t-done" current={saved} draft={draft} onChange={onChange} />);
  await user.click(button("Save draft file"));
  const review = screen.getByRole("dialog", { name: "Review private draft" });
  expect(review).toHaveTextContent("in plaintext");
  expect(review).toHaveTextContent(evidence);
  expect(saveTextFile).not.toHaveBeenCalled();
  await user.click(within(review).getByRole("button", { name: "Download plaintext draft" }));
  const json = vi.mocked(saveTextFile).mock.calls[0]![1];
  expect(JSON.parse(json).plan).toEqual(draft);
  await user.upload(screen.getByLabelText("Local draft file"), file(json));
  const replace = await screen.findByRole("dialog", { name: "Review draft file" });
  expect(replace).toHaveTextContent("private evidence notes in plaintext");
  expect(replace).toHaveTextContent("Both dates match");
  expect(replace).toHaveTextContent(evidence);
  expect(onChange).not.toHaveBeenCalled();
  await user.click(within(replace).getByRole("button", { name: "Replace editor contents" }));
  expect(onChange).toHaveBeenCalledWith(draft);
});

it("carries omitted checks but never reuses evidence for changed or stale requirements", () => {
  const checked = { ...step, acceptance: "Current check", evidence: "Current evidence" };
  const current = { revision: 2, plan: { ...plan, steps: [checked] } };
  const load = (steps: NonNullable<SessionPlanState["plan"]>, revision = 2) =>
    reconcileDraft(current, parseDraft(encodeDraft(scope, revision, steps), scope, current), true).plan.steps;
  expect(load(plan)).toEqual([checked]);
  expect(load({ ...plan, steps: [{ ...step, acceptance: "", evidence: "" }] })).toEqual([{ ...step, acceptance: "", evidence: "" }]);
  expect(load({ ...plan, steps: [{ ...step, acceptance: "New check" }] })[0]?.evidence).toBe("");
  const older = { ...step, title: "Old title", acceptance: "Old check", evidence: "Old evidence" };
  const restored = load({ ...plan, steps: [older, { ...older, id: "deleted" }] }, 1);
  expect(restored[0]).toMatchObject({ acceptance: "Current check", evidence: "" });
  expect(restored[1]).not.toHaveProperty("evidence");
});

it.each(["acceptance", "evidence"])("enforces per-step and aggregate UTF-8 limits for %s", (field) => {
  const steps = Array.from({ length: 8 }, (_, i) => ({ ...step, id: String(i), [field]: "é".repeat(1024) }));
  const valid = encodeDraft(scope, 2, { ...plan, steps });
  expect(parseDraft(valid, scope, saved).plan.steps).toEqual(steps);
  for (const tooMany of [[...steps, { ...step, [field]: "x" }], [{ ...step, [field]: "é".repeat(1025) }]]) {
    const bad = { ...JSON.parse(valid), plan: { ...plan, steps: tooMany } };
    expect(() => parseDraft(JSON.stringify(bad), scope, saved)).toThrow(/valid Orbyn/);
    expect(() => encodeDraft(scope, 2, bad.plan)).toThrow(/limits/);
  }
});
