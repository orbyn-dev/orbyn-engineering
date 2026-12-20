import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { useBotSessionFocus } from "../../bot-faces";
import { CrewActivityTab } from "../CrewActivityTab";
import { useCrewProfiles } from "../crewProfileStore";

const project: Project = {
  id: "p-app", name: "orbyn-engineering", path: "/fixture/p-app", trusted: true, is_git: true,
  managed: false, scratch: false, created_at: "2026-11-01T00:00:00Z",
};

const thread = (updatedAt: string): Thread => ({
  id: "t-poll", project_id: "p-app", title: "Polling thread", engine: "claude", model: "claude-sonnet-4-6",
  cwd: "/fixture/p-app", worktree: null, skill_profile: null, active_run: null, last_run_state: null,
  created_at: "2026-11-05T10:00:00Z", updated_at: updatedAt, scratch: false,
  lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null, position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised" },
});

beforeEach(() => {
  window.location.hash = "#/crew/activity";
  useConnection.setState({ crewPreview: true, remote: false });
  useUi.setState({ botAnimations: false });
  useBotSessionFocus.getState().clear();
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({ threads: { "t-poll": thread("2026-11-08T10:00:00Z") }, projects: { data: [project], error: null, loading: false } });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Activity records across polling", () => {
  it("keeps one Crew records section with stable rows and no duplicate-key error over repeated polls", async () => {
    const mock = installMockFetch();
    mock.reset("crew");
    const handle = mock.handle.bind(mock);
    let failOnce = true;
    vi.spyOn(mock, "handle").mockImplementation((method, path, ...rest) => {
      if (failOnce && method === "GET" && path === "/api/crew/projects/p-app/maintenance") {
        failOnce = false;
        return { status: 503, body: { code: "unavailable", message: "Maintenance unavailable" } };
      }
      return handle(method, path, ...rest);
    });
    const errors: unknown[][] = [];
    vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => { errors.push(args); });
    render(<CrewActivityTab project={project} bgRead={null} />);
    const initial = await screen.findByRole("region", { name: "Crew records" });
    const rows = initial.querySelectorAll(":scope > details").length;
    expect(rows).toBe(5);
    const outer = initial.closest("details.ch-records-disclosure") as HTMLDetailsElement | null;
    expect(outer?.open).toBe(false);
    for (const row of initial.querySelectorAll<HTMLDetailsElement>(":scope > details")) expect(row.open).toBe(false);
    fireEvent.click(within(initial).getByText("Feature health"));
    expect(within(initial).getByText("Feature health").closest("details")?.open).toBe(true);
    expect(await within(initial).findByRole("alert")).toHaveTextContent(/Could not refresh feature health/);
    fireEvent.click(within(initial).getByRole("button", { name: "Retry" }));
    await within(initial).findByRole("region", { name: "Continuous Feature Maintenance" });
    expect(screen.getAllByRole("region", { name: "Crew records" })).toHaveLength(1);

    // Each workspace refresh re-renders Activity; those repeated polls must not duplicate the record list.
    for (let wave = 1; wave <= 8; wave++) {
      await act(async () => {
        useWorkspace.setState({ threads: { "t-poll": thread(`2026-11-08T10:${String(wave).padStart(2, "0")}:00Z`) } });
        await Promise.resolve();
      });
      await waitFor(() => expect(screen.queryByText(/Updating activity/)).toBeNull());
      await act(async () => { await Promise.resolve(); });
      expect(screen.getAllByRole("region", { name: "Crew records" })).toHaveLength(1);
      expect(screen.getByRole("region", { name: "Crew records" }).querySelectorAll(":scope > details")).toHaveLength(rows);
    }

    const sameKey = errors.filter((args) => args.some((arg) => typeof arg === "string" && /same key/i.test(arg)));
    expect(sameKey).toEqual([]);
  });
});
