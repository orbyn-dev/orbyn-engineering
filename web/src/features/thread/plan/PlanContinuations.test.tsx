import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import type { SessionPlanContinuation } from "../../../generated/SessionPlanContinuation";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { getRememberedThreadMode } from "../crew/useComposerCrew";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";

const source = threads().find((thread) => thread.id === "t-done")!;
const path = "/api/threads/t-done/session-plan";
let api: ReturnType<typeof installMockFetch>;
let saved: SessionPlanState;
beforeEach(() => {
  api = installMockFetch();
  api.reset("invoice-plan");
  window.location.hash = "#/threads/t-done";
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null }, threads: { [source.id]: source } });
  saved = api.handle("GET", path).body as SessionPlanState;
});
afterEach(() => { vi.unstubAllGlobals(); });
const request = () => ({ plan_id: saved.plan!.id, expected_revision: saved.revision });
const links = () => api.handle("GET", path + "/continuations").body as SessionPlanContinuation[];

async function preview() {
  const user = userEvent.setup();
  const navigate = vi.fn();
  render(<SessionPlanDialog threadId={source.id} onClose={vi.fn()} onNavigate={navigate} />);
  await user.click(await screen.findByRole("button", { name: "Continue in new session…" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Continue in new session" }));
  return { user, navigate, dialog, create: dialog.getByRole("button", { name: "Create linked session" }) };
}

it("previews a saved checkpoint, cancels without writes, then creates an independent supervised session", async () => {
  const { user, dialog, navigate } = await preview();
  expect(dialog.getByText(/1 of 3 steps marked complete/)).toBeVisible();
  expect(dialog.getByText(/Supervised/)).toBeVisible();
  await user.click(dialog.getByText("Plan text and constraints"));
  expect(dialog.getByText(saved.plan!.markdown)).toBeVisible();
  await user.click(dialog.getByRole("button", { name: "Cancel" }));
  expect(wireWrites()).toEqual([]);
  await user.click(screen.getByRole("button", { name: "Continue in new session…" }));
  await user.click(screen.getByRole("button", { name: "Create linked session" }));
  const receipt = within(screen.getByRole("dialog", { name: "Continue in new session" }));
  const open = await receipt.findByRole("button", { name: "Open linked session" });
  expect(navigate).not.toHaveBeenCalled();
  expect(window.location.hash).toBe("#/threads/t-done");
  expect(wireWrites()).toEqual([{ method: "POST", path: path + "/continue", body: request() }]);
  const [link] = links();
  const id = link!.target_thread_id;
  expect(getRememberedThreadMode(id)).toBe("solo");
  expect(api.handle("GET", "/api/threads/" + id).body).toMatchObject({
    project_id: source.project_id, engine: source.engine, worktree: null, active_run: null, lifecycle: { permission_mode: "supervised" },
  });
  const target = "/api/threads/" + id + "/session-plan";
  expect(api.handle("GET", target).body).toEqual({ revision: 1, plan: { ...saved.plan, id: link!.target_plan_id } });
  expect(link!.target_plan_id).not.toBe(saved.plan!.id);
  expect(api.handle("GET", target + "/continuations").body).toEqual([link]);
  expect(api.handle("POST", path + "/continue", request()).body).toEqual(link);
  expect(links()).toHaveLength(1);
  await user.click(open);
  await waitFor(() => expect(navigate).toHaveBeenCalledOnce());
  expect(window.location.hash).toBe("#/threads/" + id);
});

it("rejects an obsolete revision without starting a task or retrying", async () => {
  const { user, dialog, create } = await preview();
  api.handle("POST", path, { expected_revision: saved.revision, plan: null });
  await user.click(create);
  expect(await dialog.findByRole("alert")).toHaveTextContent("The plan or linked session changed");
  expect(create).toBeDisabled();
  expect(wireWrites()).toHaveLength(1);
  expect(links()).toEqual([]);
});

it("revalidates link membership on open and never navigates to a removed target", async () => {
  const { user, dialog, create, navigate } = await preview();
  await user.click(create);
  const open = await dialog.findByRole("button", { name: "Open linked session" });
  api.handle("DELETE", "/api/threads/" + links()[0]!.target_thread_id);
  await user.click(open);
  expect(await dialog.findByRole("alert")).toHaveTextContent("unavailable in this project");
  expect(navigate).not.toHaveBeenCalled();
  expect(api.handle("POST", path + "/continue", request()).status).toBe(409);
});

it("keeps the continuation action out of a browser without desktop authority", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  render(<SessionPlanDialog threadId={source.id} onClose={vi.fn()} />);
  await screen.findByText(/desktop app to attach/);
  expect(screen.queryByRole("button", { name: "Continue in new session…" })).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("previews reopened work and excludes evidence from the linked session", async () => {
  const [first, second, third] = saved.plan!.steps;
  const steps = [{ ...first!, acceptance: "Preserve header", evidence: "Private CSV" },
    { ...second!, completed: true, depends_on: [first!.id] }, third!];
  saved = api.handle("POST", path, { expected_revision: saved.revision, plan: { ...saved.plan!, steps } }).body as SessionPlanState;
  const { user, dialog, create } = await preview();
  expect(dialog.getByText(/0 of 3 steps marked complete/)).toBeVisible();
  expect(dialog.getByText(/Evidence notes stay in this session/)).toBeVisible();
  expect(dialog.getByText("Preserve header")).toBeVisible();
  expect(dialog.queryByText(/Private CSV/)).toBeNull();
  await user.click(create);
  await dialog.findByRole("button", { name: "Open linked session" });
  const target = api.handle("GET", "/api/threads/" + links()[0]!.target_thread_id + "/session-plan").body as SessionPlanState;
  expect(target.plan?.steps[0]?.acceptance).toBe("Preserve header");
  expect(target.plan?.steps.every((step) => !step.completed && !step.evidence)).toBe(true);
});

it("explains direct and transitive reopenings before a single explicit write, keeping independent progress", async () => {
  const secret = "PRIVATE source receipt 412";
  const steps = [
    { id: "dates", title: "Inspect dates", completed: true, acceptance: "Check timezone", evidence: secret },
    { id: "export", title: "Generate CSV", completed: true, depends_on: ["dates"] },
    { id: "verify", title: "Verify totals", completed: true, depends_on: ["export"] },
    { id: "docs", title: "Read docs", completed: true },
    { id: "share", title: "Share results", completed: false, evidence: "PRIVATE unfinished receipt" },
  ];
  const update = api.handle("POST", path, { expected_revision: saved.revision, plan: { ...saved.plan!, steps } });
  expect(update.status).toBe(200);
  saved = update.body as SessionPlanState;
  const { user, dialog, create, navigate } = await preview();
  expect(dialog.getByText(/1 of 5 steps marked complete · 4 remaining · 3 reopen/)).toBeVisible();
  expect(dialog.getByText(/Check Crew handoffs in the original session before repeating work/)).toBeVisible();
  const rows = dialog.getAllByRole("listitem");
  expect(rows).toHaveLength(5);
  expect(rows[0]).toHaveTextContent("Inspect dates · Reopens");
  expect(rows[0]).toHaveTextContent("Its private evidence note stays in this session.");
  expect(rows[0]).toHaveTextContent("Check timezone");
  for (const [index, title] of [[1, "Generate CSV"], [2, "Verify totals"]] as const) {
    expect(rows[index]).toHaveTextContent(title + " · Reopens");
    expect(rows[index]).toHaveTextContent("A prerequisite reopens.");
  }
  expect(rows[3]).toHaveTextContent("Read docs · Complete");
  expect(rows[4]).toHaveTextContent("Share results · Open");
  expect(dialog.queryByText(/PRIVATE/)).toBeNull();
  expect(wireWrites()).toEqual([]);
  expect(links()).toEqual([]);
  await user.click(create);
  await dialog.findByRole("button", { name: "Open linked session" });
  expect(wireWrites()).toEqual([{ method: "POST", path: path + "/continue", body: request() }]);
  expect(navigate).not.toHaveBeenCalled();
  const targetPath = "/api/threads/" + links()[0]!.target_thread_id + "/session-plan";
  const target = api.handle("GET", targetPath).body as SessionPlanState;
  expect(target.plan?.steps.map((step) => step.completed)).toEqual([false, false, false, true, false]);
  expect(target.plan?.steps[0]?.acceptance).toBe("Check timezone");
  expect(target.plan?.steps[2]?.depends_on).toEqual(["export"]);
  expect(target.plan?.steps.every((step) => !step.evidence)).toBe(true);
  expect(JSON.stringify(target)).not.toContain("PRIVATE");
  expect(api.handle("GET", path).body).toEqual(saved);
  expect(saved.plan?.steps[0]?.evidence).toBe(secret);
});
