import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import { useWorkspace } from "../../../product/state/workspace";
import { useConnection } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { NeedsYouShared } from "../../crew";
import { installMockFetch } from "../../../test-support";
import { CommandPalette } from "../palette/CommandPalette";
import { closeProjectOverview, openProjectOverview, useOverviewProject } from "./overviewState";
import { ProjectOverviewHost } from "./ProjectOverview";

const ready = <T,>(data: T) => ({ data, loading: false, error: null });
const path = "/api/projects/p-app/session-plans";
const plan = { id: "", title: "Invoice exports", markdown: "Private body", constraints: "", steps: [] };
let api: ReturnType<typeof installMockFetch>;
const urls = () => vi.mocked(fetch).mock.calls.map(([url]) => String(url));

beforeEach(() => {
  closeProjectOverview();
  api = installMockFetch();
  const all = threads();
  useWorkspace.setState({
    projects: ready(projects),
    threads: Object.fromEntries(all.map((thread) => [thread.id, thread])),
    threadIds: { "p-app": ready(all.map((thread) => thread.id)) },
    approvals: ready([]),
  });
  api.handle("POST", "/api/threads/t-done/session-plan", { expected_revision: 0, plan });
});

function open(id = "p-app") {
  openProjectOverview(id);
  render(<ProjectOverviewHost PlanDialog={({ threadId }) => <p>Reading {threadId}</p>} />);
}

it("eng2-project-overview: reads one scoped summary and opens only the selected plan", async () => {
  const user = userEvent.setup();
  open();
  const row = await screen.findByRole("button", { name: /Invoice exports/ });
  expect(urls().filter((url) => url.endsWith("/session-plans"))).toEqual([path]);
  expect(urls().some((url) => url.includes("/api/threads/") || url.includes("/api/pulls"))).toBe(false);
  expect(screen.queryByText("Private body")).toBeNull();
  await user.click(row);
  expect(screen.getByText("Reading t-done")).toBeVisible();
});

it("retries unavailable plans without removing the new session action", async () => {
  const user = userEvent.setup();
  api.fail(path, 1, 503, "unavailable", "Summary unavailable", "GET");
  open();
  const failed = await screen.findByText("Couldn’t read session plans");
  expect(screen.getByRole("button", { name: "New session" })).toBeEnabled();
  await user.click(within(failed).getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("button", { name: /Invoice exports/ })).toBeVisible();
});

it("collapses multiple load failures into one summary alert with a single Retry button", async () => {
  const user = userEvent.setup();
  api.fail(path, 1, 503, "unavailable", "Summary unavailable", "GET");
  api.fail("/api/tasks", 1, 503, "unavailable", "Tasks unavailable", "GET");
  open();
  const alert = await screen.findByRole("alert");
  expect(screen.getAllByRole("alert")).toHaveLength(1);
  expect(alert).toHaveTextContent("Couldn’t read session plans, scheduled jobs");
  const retryButtons = within(alert).getAllByRole("button", { name: "Retry" });
  expect(retryButtons).toHaveLength(1);
  await user.click(retryButtons[0]!);
  expect(await screen.findByRole("button", { name: /Invoice exports/ })).toBeVisible();
});

it("waits for trust before fetching project data", () => {
  open("p-new");
  expect(screen.getByRole("button", { name: /Review trust/ })).toBeVisible();
  expect(urls()).toEqual([]);
});

it("selects the requested project from the palette", async () => {
  const user = userEvent.setup();
  const close = vi.fn();
  render(<CommandPalette start="root" onClose={close} />);
  await user.click(await screen.findByRole("button", { name: /Project overview/ }));
  await user.click(await screen.findByRole("button", { name: /marketing-site/ }));
  expect(close).toHaveBeenCalled();
  expect(useOverviewProject.getState()).toBe("p-site");
});

it("keeps another project's Needs you rows after leaving a scoped Inbox", async () => {
  useConnection.setState({ crewPreview: true, remote: false });
  api.reset("crew-empty");
  useWorkspace.setState({ threadIds: { "p-app": ready(["t-done"]), "p-site": ready(["t-unmanaged"]) } });
  const real = globalThis.fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (String(input) === "/api/crew/needs-you") {
      return new Response(JSON.stringify({
        items: [{
          id: "task-site", kind: "task_needs_person", project_id: "p-site", crew_id: "crew-site",
          since: "2026-11-07T14:02:00Z", dismissible: false, question_hidden: false,
          name: "Rewrite hero copy", reason: "Which headline wins?", question: "Which headline wins?",
          thread_id: "t-unmanaged",
        }],
        count: 1,
      }), { status: 200, headers: { "Content-Type": "application/json" } });
    }
    return real(input, init);
  }));
  act(() => navigate({ name: "crew", tab: "inbox", repo: "p-app" }));
  render(
    <NeedsYouShared>
      <ProjectOverviewHost PlanDialog={({ threadId }) => <p>Reading {threadId}</p>} />
    </NeedsYouShared>,
  );
  act(() => navigate({ name: "project", projectId: "p-site" }));
  act(() => openProjectOverview("p-site"));
  expect(await screen.findByRole("button", { name: /Rewrite hero copy with aider/ })).toBeVisible();
});
