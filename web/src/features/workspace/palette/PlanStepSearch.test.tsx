import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects } from "../../../../mock/fixtures";
import { useConnection } from "../../../product/state/connection";
import { usePlanStepTarget } from "../../../product/state/planStep";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { CommandPalette } from "./CommandPalette";

const ready = <T,>(data: T) => ({ data, error: null, loading: false });
const path = "/api/projects/p-app/session-plans/search";
const title = "Resolve two failed date edits";
const hits = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url) === path);
const row = () => screen.findByRole("option", { name: /Resolve two failed date edits · Open · Open session · orbyn-engineering-app · Check invoice dates · 1\/3/ });
let mock: ReturnType<typeof installMockFetch>;

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("invoice-jump");
  window.location.hash = "#/threads/t-tools";
  window.localStorage.clear();
  useConnection.setState({ offline: false, serviceDown: false, remote: false });
  useWorkspace.setState({
    projects: ready(projects),
    threads: Object.fromEntries(mock.threads.map((thread) => [thread.id, thread])),
    threadIds: { "p-app": ready(["t-tools", "t-done"]) },
  });
});

afterEach(() => {
  usePlanStepTarget.setState(null, true);
  vi.unstubAllGlobals();
});

async function open(query: string) {
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={vi.fn()} />);
  await user.click(screen.getByRole("option", { name: "Search plan steps" }));
  const field = screen.getByRole("combobox", { name: "Search plan steps" });
  await user.type(field, query);
  return { user, field };
}

it("debounces local POSTs, counts Unicode characters and keeps the search out of URLs and storage", async () => {
  const { user, field } = await open("🍎");
  expect(screen.getByText(/at least 2 characters/)).toBeVisible();
  expect(hits()).toHaveLength(0);
  await user.clear(field);
  await user.type(field, "failed date");
  const match = await row();
  expect(match).toBeVisible();
  expect(screen.getByRole("listbox", { name: "Plan steps" })).toHaveAttribute("id", "step-matches");
  expect(field).toHaveAttribute("aria-activedescendant", match.id);
  expect(hits()).toHaveLength(1);
  expect(hits()[0]?.[1]?.method).toBe("POST");
  expect(JSON.parse(String(hits()[0]?.[1]?.body))).toEqual({ query: "failed date" });
  expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/search/messages") || String(url).includes("failed"))).toBe(false);
  await user.keyboard("{Enter}");
  await waitFor(() => expect(window.location.hash).toBe("#/threads/t-done"));
  expect(JSON.parse(String(hits()[1]?.[1]?.body)).selection).toMatchObject({ thread_id: "t-done", step_id: "dates", revision: 2 });
  expect(usePlanStepTarget.getState()).toMatchObject({ projectId: "p-app", step_id: "dates", revision: 2 });
  expect(JSON.stringify(window.localStorage)).not.toContain("failed date");
});

it.each(["detached", "revised"] as const)("rejects a %s plan between the search and Enter", async (kind) => {
  const { user } = await open("failed date");
  await row();
  const planPath = "/api/threads/t-done/session-plan";
  const state = mock.handle("GET", planPath).body as { revision: number; plan: object };
  expect(mock.handle("POST", planPath, { expected_revision: state.revision, plan: kind === "detached" ? null : state.plan }).status).toBe(200);
  await user.keyboard("{Enter}");
  expect(await screen.findByText(/This step changed/)).toBeVisible();
  expect(screen.queryByText(title)).toBeNull();
  expect(window.location.hash).toBe("#/threads/t-tools");
  expect(usePlanStepTarget.getState()).toBeNull();
});

it.each(["moved", "revoked"] as const)("rejects a late selection after the target is %s", async (kind) => {
  const { user } = await open("failed date");
  await row();
  const original = globalThis.fetch;
  let finish!: () => void;
  vi.stubGlobal("fetch", vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
    const response = await original(url, init);
    if (String(url) === path) await new Promise<void>((done) => { finish = done; });
    return response;
  }));
  await user.keyboard("{Enter}");
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  await act(async () => {
    if (kind === "revoked") useWorkspace.setState({ projects: ready(projects.map((project) => ({ ...project, trusted: false }))) });
    else useWorkspace.setState(({ threads }) => ({
      threads: { ...threads, "t-done": { ...threads["t-done"]!, project_id: "p-site" } },
    }));
    finish();
  });
  expect(screen.queryByText(title)).toBeNull();
  expect(usePlanStepTarget.getState()).toBeNull();
  expect(window.location.hash).toBe("#/threads/t-tools");
});

it("labels bounded answers and discards a late result from a previous query", async () => {
  const original = globalThis.fetch;
  let finish!: () => void;
  vi.stubGlobal("fetch", vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
    if (String(url) !== path) return original(url, init);
    const body = JSON.parse(String(init?.body));
    if (body.query === "failed") await new Promise<void>((done) => { finish = done; });
    const result = mock.handle("POST", path, body).body as object;
    return new Response(JSON.stringify({ ...result, partial: true }));
  }));
  const { user, field } = await open("failed");
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  await user.clear(field);
  await user.type(field, "column");
  expect(await screen.findByRole("option", { name: /Check column order · Complete/ })).toBeVisible();
  expect(screen.getByText(/Showing limited results/)).toBeVisible();
  await act(async () => { finish(); });
  expect(screen.queryByText(title)).toBeNull();
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByRole("combobox", { name: "Search" })).toHaveValue("");
});

it("removes prior step titles if the service withdraws access during verification", async () => {
  const { user } = await open("failed");
  await row();
  const original = globalThis.fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: RequestInfo | URL, init?: RequestInit) =>
    String(url) === path ? new Response(JSON.stringify({ code: "forbidden", message: "Access revoked" }), { status: 403 }) : original(url, init)));
  await user.keyboard("{Enter}");
  expect(await screen.findByText("This step is no longer available.")).toBeVisible();
  expect(screen.queryByText(title)).toBeNull();
  expect(usePlanStepTarget.getState()).toBeNull();
});
