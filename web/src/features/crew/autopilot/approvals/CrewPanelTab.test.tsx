import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { AutopilotReviewItem } from "../../../../generated/AutopilotReviewItem";
import type { CapacityState } from "../../../../generated/CapacityState";
import type { Project } from "../../../../generated/Project";
import type { ReviewCoverage } from "../../../../generated/ReviewCoverage";
import { useWorkspace } from "../../../../product/state/workspace";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { CrewPanelTab } from "./CrewPanelTab";
import { useCrewPanelFocus } from "./crewPanelFocus";
import { useWatchFocus } from "./watchFocus";
const project = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;
const planner = { id: "p-planner", name: "orbyn-planner", trusted: true, is_git: true, path: "/fixture/planner" } as Project;
let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = ""; useConnection.setState({ crewPreview: true });
  window.localStorage.clear();
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  useWatchFocus.getState().clear();
  useCrewPanelFocus.getState().clear();
});

const crewWrites = () =>
  vi.mocked(fetch).mock.calls.filter(([input, init]) => String(input).startsWith("/api/crew/") && (init?.method ?? "GET") !== "GET");

describe("the Crew tab body", () => {
  it("shows a loading state while it reads the project's background crews", () => {
    mock.reset("crew-background");
    render(<CrewPanelTab />);
    expect(screen.getByText("Reading background crews")).toBeInTheDocument();
  });

  it("shows Open in Crew in the body header, without Preview or a second visible Crew heading", () => {
    mock.reset("crew-background");
    render(<CrewPanelTab />);
    const body = screen.getByRole("region", { name: "Crew" });
    expect(within(body).queryByText("Preview")).toBeNull();
    expect(within(body).getByRole("button", { name: "Open in Crew" })).toBeVisible();
    expect(within(body).queryByText("Crew")).toBeNull();
    expect(body.querySelector(".cx-phd2 b")).toBeNull();
  });

  it("says there is no git project instead of reading crews", async () => {
    useWorkspace.setState({ projects: { data: [], loading: false, error: null } });
    render(<CrewPanelTab />);
    expect(await screen.findByText("Open a Git project")).toBeVisible();
    expect(screen.queryByRole("list", { name: "Background crews" })).toBeNull();
    expect(vi.mocked(fetch)).not.toHaveBeenCalled();
  });

  it("says there are no background crews yet", async () => {
    mock.reset("crew-background-empty");
    render(<CrewPanelTab />);
    expect(await screen.findByText("No background crews yet")).toBeVisible();
    expect(screen.queryByRole("list", { name: "Background crews" })).toBeNull();
  });

  it("draws the project's background crews as cards under the Crew views", async () => {
    mock.reset("crew-background");
    render(<CrewPanelTab />);
    const list = await screen.findByRole("list", { name: "Background crews" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(4);
    expect(within(list).getByText("Dependency bump")).toBeVisible();
    expect(within(list).getByText("Fix failing CI")).toBeVisible();
    expect(screen.getByRole("tablist", { name: "Crew views" })).toHaveTextContent("Background");
    expect(screen.getByRole("tab", { name: "Background" })).toHaveAttribute("aria-selected", "true");
  });

  it("opens the Background view in Crew from Open in Crew, and from a card, sending no write", async () => {
    mock.reset("crew-background");
    const user = userEvent.setup();
    render(<CrewPanelTab />);
    await screen.findByRole("list", { name: "Background crews" });

    await user.click(screen.getByRole("button", { name: "Open in Crew" }));
    expect(window.location.hash).toBe("#/crew/activity?filter=watches");

    await user.click(screen.getByRole("button", { name: /^Fix failing CI/ }));
    expect(window.location.hash).toBe("#/crew/activity?filter=watches");
    expect(crewWrites()).toEqual([]);
    expect(vi.mocked(fetch).mock.calls.every(([, init]) => (init?.method ?? "GET") === "GET")).toBe(true);
  });

  it("asks the Background view for a watch when its card is chosen", async () => {
    mock.reset("crew-background-watch");
    const user = userEvent.setup();
    render(<CrewPanelTab />);
    const list = await screen.findByRole("list", { name: "Background crews" });
    await user.click(within(list).getByText("Docs links").closest("button")!);
    expect(useWatchFocus.getState()).toMatchObject({ id: "bg-watch-docs", project: "p-app" });
    expect(window.location.hash).toBe("#/crew/activity?filter=watches");
    expect(crewWrites()).toEqual([]);
  });

  it("shows Daily budget reached as a muted chip with next window in the narrow panel without an error alert", async () => {
    mock.reset("crew-background-daily-budget");
    render(<CrewPanelTab />);
    const list = await screen.findByRole("list", { name: "Background crews" });
    const card = within(list).getByText("Nightly flaky scan").closest("button")!;
    const chip = within(card).getByText("Daily budget reached", { selector: ".ap-chip" });
    expect(chip).toHaveClass("ap-chip-dim");
    expect(chip).not.toHaveClass("ap-chip-am");
    expect(card).toHaveTextContent(/Next window \w{3} \d{1,2} \w{3}, \d\d:\d\d/);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(document.querySelector(".ap-error")).toBeNull();
  });

  it("switches between Background and Merge queue via click and arrow keys, and keeps the merge queue view when opening Crew", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<CrewPanelTab />);
    const tablist = screen.getByRole("tablist", { name: "Crew views" });
    const bgTab = within(tablist).getByRole("tab", { name: "Background" });
    const mqTab = within(tablist).getByRole("tab", { name: "Merge queue" });
    expect(bgTab).toHaveAttribute("aria-selected", "true");
    expect(mqTab).toHaveAttribute("aria-selected", "false");

    bgTab.focus();
    await user.keyboard("{ArrowRight}");
    expect(mqTab).toHaveFocus();
    expect(mqTab).toHaveAttribute("aria-selected", "true");
    expect(bgTab).toHaveAttribute("aria-selected", "false");

    const queue = await screen.findByRole("region", { name: "Merge queue" });
    expect(within(queue).getByText("task-keys")).toBeVisible();
    expect(within(queue).getByText("Re-checking combined")).toBeVisible();
    expect(within(queue).getByText("task-docs")).toBeVisible();
    expect(screen.queryByRole("region", { name: "How the queue works" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Merging is code" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Open in Crew" }));
    expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&view=merge-queue");

    window.location.hash = "";
    await user.click(within(queue).getByText("task-redirect").closest("button")!);
    expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&view=merge-queue");
    expect(crewWrites()).toEqual([]);

    mqTab.focus();
    await user.keyboard("{ArrowLeft}");
    expect(bgTab).toHaveFocus();
    expect(bgTab).toHaveAttribute("aria-selected", "true");
  });

  it("renders Merge queue empty and error+retry states in compact mode even without a git project", async () => {
    useWorkspace.setState({ projects: { data: [], loading: false, error: null } });
    mock.reset("crew-empty");
    const user = userEvent.setup();
    const first = render(<CrewPanelTab />);
    await user.click(screen.getByRole("tab", { name: "Merge queue" }));
    expect(await screen.findByText("Nothing in the merge queue")).toBeVisible();
    first.unmount();

    const realFetch = globalThis.fetch;
    let failing = true;
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) =>
      failing && input.startsWith("/api/crew/autopilot/merge-queue")
        ? new Response(JSON.stringify({ code: "internal", message: "Queue unavailable." }), { status: 500 })
        : realFetch(input, init)));
    try {
      mock.reset("crew-review-queue");
      useCrewPanelFocus.getState().ask("merge-queue");
      const { unmount } = render(<CrewPanelTab />);
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveTextContent("Can’t read the merge queue");
      failing = false;
      await user.click(within(alert).getByRole("button", { name: "Retry" }));
      expect(await screen.findByText("task-keys")).toBeVisible();
      expect(screen.queryByRole("alert")).toBeNull();
      unmount();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("opens directly on Merge queue when useCrewPanelFocus asks and clears the store", async () => {
    mock.reset("crew-review-queue");
    useCrewPanelFocus.getState().ask("merge-queue");
    render(<CrewPanelTab />);
    expect(screen.getByRole("tab", { name: "Merge queue" })).toHaveAttribute("aria-selected", "true");
    expect(useCrewPanelFocus.getState().view).toBeNull();
    expect(await screen.findByText("task-keys")).toBeVisible();

    act(() => {
      useCrewPanelFocus.getState().ask("background");
    });
    expect(await screen.findByRole("list", { name: "Background crews" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Background" })).toHaveAttribute("aria-selected", "true");
    expect(useCrewPanelFocus.getState().view).toBeNull();
  });

  it("lists all 5 views and supports roving ArrowRight, ArrowLeft, Home, and End keyboard navigation", async () => {
    mock.reset("crew-background");
    const user = userEvent.setup();
    render(<CrewPanelTab />);
    const tablist = screen.getByRole("tablist", { name: "Crew views" });
    const tabs = within(tablist).getAllByRole("tab");
    expect(tabs.map((tab) => tab.textContent)).toEqual(["Background", "Merge queue", "Dashboard", "Capacity", "Coverage"]);

    const expectSelected = (name: string) => {
      for (const tab of tabs) {
        const match = tab.textContent === name;
        expect(tab).toHaveAttribute("aria-selected", match ? "true" : "false");
        expect(tab).toHaveAttribute("tabindex", match ? "0" : "-1");
      }
    };

    tabs[0]!.focus();
    expectSelected("Background");

    await user.keyboard("{ArrowRight}");
    expect(tabs[1]).toHaveFocus();
    expectSelected("Merge queue");

    await user.keyboard("{ArrowRight}");
    expect(tabs[2]).toHaveFocus();
    expectSelected("Dashboard");

    await user.keyboard("{ArrowRight}");
    expect(tabs[3]).toHaveFocus();
    expectSelected("Capacity");

    await user.keyboard("{ArrowRight}");
    expect(tabs[4]).toHaveFocus();
    expectSelected("Coverage");

    await user.keyboard("{ArrowRight}");
    expect(tabs[0]).toHaveFocus();
    expectSelected("Background");

    await user.keyboard("{End}");
    expect(tabs[4]).toHaveFocus();
    expectSelected("Coverage");

    await user.keyboard("{ArrowLeft}");
    expect(tabs[3]).toHaveFocus();
    expectSelected("Capacity");

    await user.keyboard("{Home}");
    expect(tabs[0]).toHaveFocus();
    expectSelected("Background");
  });

  it("renders Dashboard compact single-column tiles without mutating the hash on period/project switch, and routes Open in Crew with chosen repo/days", async () => {
    useWorkspace.setState({ projects: { data: [project, planner], loading: false, error: null } });
    const realFetch = globalThis.fetch;
    const dashboardOf = (proj: string, days: number) => ({
      project: proj,
      days,
      as_of: 1_762_500_000,
      min_rate_sample: 10,
      min_median_sample: 5,
      merges: proj === "p-planner" ? 14 : 38,
      unaided: proj === "p-planner" ? 12 : 27,
      reverted: proj === "p-planner" ? 0 : 2,
      reverted_auto: proj === "p-planner" ? 0 : 1,
      reverted_by_person: proj === "p-planner" ? 0 : 1,
      cycle: { median_s: 2460, p90_s: 7500 },
      weeks: [{ start: 1_761_523_200, merges: 12, unaided: 9, reverted: 1 }],
      engines: [{ name: "claude", merges: 21, unaided: 16, reverted: 1, cost: { unit: "tokens", amount: 6_100_000 } }],
      areas: [{ name: "web/auth", merges: 15, unaided: 8, reverted: 2 }],
      reverts: [],
      recent: [],
      truncated: false,
    });
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.startsWith("/api/projects")) {
        return new Response(JSON.stringify([project, planner]), { status: 200 });
      }
      if (url.startsWith("/api/crew/dashboard?")) {
        const q = new URL(url, "http://x").searchParams;
        return new Response(JSON.stringify(dashboardOf(q.get("project") ?? "p-app", Number(q.get("days") ?? 60))), { status: 200 });
      }
      return realFetch(input, init);
    }));
    try {
      mock.reset("crew");
      const user = userEvent.setup();
      useCrewPanelFocus.getState().ask("dashboard");
      const { container } = render(<CrewPanelTab />);
      expect(await screen.findByText("71%")).toBeVisible();
      expect(container.querySelector(".cx-dash")).toHaveAttribute("data-compact", "");
      expect(container.querySelector(".cx-t10bars")).toBeNull();
      expect(container.querySelector(".cx-aptb")).toBeNull();
      expect(container.querySelector(".cx-t13tl")).toBeNull();
      expect(container.textContent).not.toContain("Over time");

      await user.click(screen.getByRole("radio", { name: "30 days" }));
      expect(window.location.hash).toBe("");

      await user.click(screen.getByRole("button", { name: /Project:/ }));
      const menu = screen.getByRole("menu", { name: "Project" });
      expect(within(menu).queryByRole("menuitemradio", { name: "All projects" })).toBeNull();
      await user.click(within(menu).getByRole("menuitemradio", { name: /orbyn-planner/ }));
      expect(await screen.findByText("86%")).toBeVisible();
      expect(window.location.hash).toBe("");

      await user.click(screen.getByRole("button", { name: "Open in Crew" }));
      expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&view=dashboard&project=p-planner");
      expect(crewWrites()).toEqual([]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("renders Capacity over, off, within limit, resumed, and partial-failure states with read-only High waiting cards and expected routes", async () => {
    const baseState = (over: Partial<CapacityState> = {}): CapacityState => ({
      project: "p-app",
      waiting: 5,
      limit: 8,
      sampling: "off",
      pause_enabled: false,
      settings_saved: true,
      paused: null,
      plan: [],
      held: [],
      picked: [],
      ...over,
    });
    const highWithDue: AutopilotReviewItem = {
      task_id: "task-keys",
      risk: "high",
      reasons: ["touches auth/"],
      merge_commit: "9be4410c0ffee0123456789abcdef0123456789a",
      before_commit: "f1a0c63c0ffee0123456789abcdef0123456789a",
      candidate: "crew/keys-rotate",
      files: 3,
      lines: 41,
      merged_unix: 1_793_900_000,
      due_unix: 1_793_910_000,
      overdue: false,
      proof: { task_checks: [{ check: "tests", outcome: "passed" }] },
      not_verified: ["load check"],
      cost: {},
      watch: "green",
      needs_person: null,
      review_state: "pending",
    };
    const highNoDue: AutopilotReviewItem = {
      ...highWithDue,
      task_id: "task-redirect",
      candidate: "crew/redirect-impl",
      due_unix: null,
      overdue: false,
      proof: {},
      not_verified: [],
    };
    const mediumItem: AutopilotReviewItem = {
      ...highWithDue,
      task_id: "task-docs",
      risk: "medium",
      candidate: "crew/docs-login",
      overdue: true,
    };

    let currentCap: CapacityState = baseState({
      pause_enabled: true,
      waiting: 9,
      paused: { waiting: 9, limit: 8 },
      held: [{ id: "h1", kind: "comment_fix", key: "k1", state: "held", waiting: 9, limit: 8, first_seen_unix: 100, last_seen_unix: 200, started_unix: null }],
    });
    let queueFail = false;

    const realFetch = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.startsWith("/api/crew/capacity?")) {
        return new Response(JSON.stringify(currentCap), { status: 200 });
      }
      if (url.startsWith("/api/crew/autopilot/review")) {
        if (queueFail) return new Response(JSON.stringify({ code: "internal", message: "Queue down." }), { status: 500 });
        return new Response(JSON.stringify({ items: [highWithDue, highNoDue, mediumItem], total: 3, next_offset: null, waiting_elsewhere: [], now_unix: 1_793_905_000 }), { status: 200 });
      }
      return realFetch(input, init);
    }));

    try {
      mock.reset("crew-capacity-over");
      const user = userEvent.setup();
      useCrewPanelFocus.getState().ask("capacity");
      const first = render(<CrewPanelTab />);
      const panel = await screen.findByRole("region", { name: "Review capacity" });
      expect(await within(panel).findByText("New low-priority starts are paused")).toBeVisible();
      expect(within(panel).getByText("Paused")).toHaveClass("cx-apchip", "cx-dim");
      expect(within(panel).getByText(/1 paused start is waiting for queue space/)).toBeVisible();

      const list = within(panel).getByRole("list", { name: "High waiting changes" });
      expect(within(list).getAllByRole("listitem")).toHaveLength(2);
      expect(within(list).getByText("crew/keys-rotate")).toBeVisible();
      expect(within(list).getByText(/Checks 1 of 1/)).toBeVisible();
      expect(within(list).getByText(/Review by /)).toBeVisible();
      expect(within(list).getByText("crew/redirect-impl")).toBeVisible();
      expect(within(list).queryByText(/2 h left/)).toBeNull();
      expect(within(panel).getByText("1 more Medium change. Open in Crew shows the whole queue.")).toBeVisible();
      expect(within(panel).queryByText("crew/docs-login")).toBeNull();
      expect(within(panel).queryByRole("button", { name: /Save|Change the limit|Set a limit/ })).toBeNull();
      expect(within(panel).queryByRole("switch")).toBeNull();

      expect(within(panel).getByRole("link", { name: "Limit settings" })).toHaveAttribute("href", "#/settings/crew/capacity?repo=p-app");
      expect(within(panel).getByRole("link", { name: "Open in Crew" })).toHaveAttribute("href", "#/crew/activity?filter=reviewer");
      await user.click(screen.getByRole("button", { name: "Open in Crew" }));
      expect(window.location.hash).toBe("#/settings/crew/capacity?repo=p-app");
      expect(crewWrites()).toEqual([]);
      first.unmount();

      // off
      currentCap = baseState({ pause_enabled: false, settings_saved: false, waiting: 2 });
      useCrewPanelFocus.getState().ask("capacity");
      const offRender = render(<CrewPanelTab />);
      expect(await screen.findByText("Pausing is off")).toBeVisible();
      expect(screen.getByText("Off")).toHaveClass("cx-apchip", "cx-dim");
      expect(screen.getByText(/default is 8 \(not saved yet\)/)).toBeVisible();
      offRender.unmount();

      // within limit
      currentCap = baseState({ pause_enabled: true, paused: null, waiting: 4, limit: 8 });
      useCrewPanelFocus.getState().ask("capacity");
      const withinRender = render(<CrewPanelTab />);
      expect(await screen.findByText("Within your review limit")).toBeVisible();
      expect(screen.getByText("Active")).toHaveClass("cx-apchip");
      expect(screen.getByText(/4 changes are waiting, under your limit of 8/)).toBeVisible();
      withinRender.unmount();

      // resumed
      currentCap = baseState({
        pause_enabled: true,
        paused: null,
        waiting: 6,
        limit: 8,
        held: [{ id: "h1", kind: "comment_fix", key: "k1", state: "started", waiting: 9, limit: 8, first_seen_unix: 100, last_seen_unix: 200, started_unix: 500 }],
      });
      useCrewPanelFocus.getState().ask("capacity");
      const resumedRender = render(<CrewPanelTab />);
      expect(await screen.findByText("New low-priority starts have resumed")).toBeVisible();
      expect(screen.getByText(/1 paused task began/)).toBeVisible();
      resumedRender.unmount();

      // partial failure: queue fails while capacity state stays visible
      queueFail = true;
      useCrewPanelFocus.getState().ask("capacity");
      const partialRender = render(<CrewPanelTab />);
      expect(await screen.findByText("New low-priority starts have resumed")).toBeVisible();
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveTextContent("Can’t read waiting changes");
      queueFail = false;
      await user.click(within(alert).getByRole("button", { name: "Retry" }));
      expect(await screen.findByText("crew/keys-rotate")).toBeVisible();
      expect(screen.queryByRole("alert")).toBeNull();
      partialRender.unmount();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("renders Coverage cards, empty/not-begun state, error+retry, and Open in Crew route without tables or Sample data", async () => {
    const emptyCoverage: ReviewCoverage = {
      project: "p-app",
      began_unix: null,
      as_of_unix: 1_793_984_400,
      merges: 0,
      not_measured_merges: 4,
      agent_lines: 0,
      reviewed_lines: 0,
      in_queue_lines: 0,
      areas: [],
      engines: [],
    };
    let mode: "ok" | "empty" | "error" = "ok";
    const realFetch = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.startsWith("/api/crew/capacity/coverage")) {
        if (mode === "error") return new Response(JSON.stringify({ code: "internal", message: "Notes unreadable." }), { status: 500 });
        if (mode === "empty") return new Response(JSON.stringify(emptyCoverage), { status: 200 });
      }
      return realFetch(input, init);
    }));

    try {
      mock.reset("crew-capacity");
      const user = userEvent.setup();
      useCrewPanelFocus.getState().ask("coverage");
      const first = render(<CrewPanelTab />);
      const panel = await screen.findByRole("region", { name: "Review coverage" });
      expect(await within(panel).findByText("3,660 agent or unconfirmed lines · 62% not read")).toBeVisible();
      expect(within(panel).getByText("This device only")).toBeVisible();
      expect(within(panel).queryByText("Sample data")).toBeNull();
      expect(within(panel).getByText(/2,280 of 3,660 lines no person has read/)).toBeVisible();
      expect(within(panel).getByText(/14 merges are Not\smeasured/)).toBeVisible();

      const areas = within(panel).getByRole("list", { name: "Coverage by area" });
      expect(within(areas).getAllByRole("listitem")).toHaveLength(4);
      expect(within(areas).getByText("web/auth")).toBeVisible();
      expect(within(areas).getByText("Reviewed 910 · In your queue 200 · Not in a queue 310")).toBeVisible();
      expect(within(areas).queryByRole("link", { name: "web/auth" })).toBeNull();
      expect(panel.textContent).not.toContain("By engine");
      expect(panel.querySelector(".cx-aptb")).toBeNull();
      expect(within(panel).getByRole("link", { name: "Open in Crew" })).toHaveAttribute("href", "#/settings/crew/capacity/coverage?repo=p-app");

      await user.click(screen.getByRole("button", { name: "Open in Crew" }));
      expect(window.location.hash).toBe("#/settings/crew/capacity/coverage?repo=p-app");
      expect(crewWrites()).toEqual([]);
      first.unmount();

      mode = "empty";
      useCrewPanelFocus.getState().ask("coverage");
      const emptyRender = render(<CrewPanelTab />);
      expect(await screen.findByText("No agent-written lines are recorded yet")).toBeVisible();
      expect(screen.getByText(/4 merges are Not\smeasured/)).toBeVisible();
      emptyRender.unmount();

      mode = "error";
      useCrewPanelFocus.getState().ask("coverage");
      render(<CrewPanelTab />);
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveTextContent("Couldn’t read the provenance notes");
      mode = "ok";
      await user.click(within(alert).getByRole("button", { name: "Retry" }));
      expect(await screen.findByText("3,660 agent or unconfirmed lines · 62% not read")).toBeVisible();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("opens directly on Dashboard, Capacity, and Coverage via useCrewPanelFocus and clears focus", async () => {
    mock.reset("crew-capacity");
    useCrewPanelFocus.getState().ask("dashboard");
    render(<CrewPanelTab />);
    expect(screen.getByRole("tab", { name: "Dashboard" })).toHaveAttribute("aria-selected", "true");
    expect(useCrewPanelFocus.getState().view).toBeNull();
    await waitFor(() => expect(screen.getByRole("heading", { name: "Dashboard" })).toBeVisible());

    act(() => {
      useCrewPanelFocus.getState().ask("capacity");
    });
    expect(screen.getByRole("tab", { name: "Capacity" })).toHaveAttribute("aria-selected", "true");
    expect(useCrewPanelFocus.getState().view).toBeNull();
    expect(await screen.findByRole("region", { name: "Review capacity" })).toBeVisible();

    act(() => {
      useCrewPanelFocus.getState().ask("coverage");
    });
    expect(screen.getByRole("tab", { name: "Coverage" })).toHaveAttribute("aria-selected", "true");
    expect(useCrewPanelFocus.getState().view).toBeNull();
    expect(await screen.findByRole("region", { name: "Review coverage" })).toBeVisible();
  });

  it("routes Dashboard Open in Crew to single repo when localStorage holds ALL, and preserves choice across tab switches when localStorage throws", async () => {
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "*", days: 60 }));
    useWorkspace.setState({ projects: { data: [project, planner], loading: false, error: null } });
    const realFetch = globalThis.fetch;
    const dashboardOf = (proj: string, days: number) => ({
      project: proj,
      days,
      as_of: 1_762_500_000,
      min_rate_sample: 10,
      min_median_sample: 5,
      merges: proj === "p-planner" ? 14 : 38,
      unaided: proj === "p-planner" ? 12 : 27,
      reverted: 0,
      reverted_auto: 0,
      reverted_by_person: 0,
      cycle: null,
      weeks: [],
      engines: [],
      areas: [],
      reverts: [],
      recent: [],
      truncated: false,
    });
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.startsWith("/api/projects")) return new Response(JSON.stringify([project, planner]), { status: 200 });
      if (url.startsWith("/api/crew/dashboard?")) {
        const q = new URL(url, "http://x").searchParams;
        return new Response(JSON.stringify(dashboardOf(q.get("project") ?? "p-app", Number(q.get("days") ?? 60))), { status: 200 });
      }
      return realFetch(input, init);
    }));
    try {
      mock.reset("crew");
      const user = userEvent.setup();
      useCrewPanelFocus.getState().ask("dashboard");
      const first = render(<CrewPanelTab />);
      expect(await screen.findByText("71%")).toBeVisible();
      await user.click(screen.getByRole("button", { name: "Open in Crew" }));
      expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&view=dashboard&project=p-app");
      first.unmount();

      window.location.hash = "";
      vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
        throw new Error("storage blocked");
      });
      vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
        throw new Error("storage blocked");
      });
      useCrewPanelFocus.getState().ask("dashboard");
      render(<CrewPanelTab />);
      expect(await screen.findByText("71%")).toBeVisible();
      await user.click(screen.getByRole("radio", { name: "30 days" }));
      await user.click(screen.getByRole("button", { name: /Project:/ }));
      await user.click(within(screen.getByRole("menu", { name: "Project" })).getByRole("menuitemradio", { name: /orbyn-planner/ }));
      expect(await screen.findByText("86%")).toBeVisible();

      await user.click(screen.getByRole("tab", { name: "Background" }));
      await user.click(screen.getByRole("tab", { name: "Dashboard" }));
      expect(await screen.findByText("86%")).toBeVisible();
      expect(screen.getByRole("radio", { name: "30 days" })).toHaveAttribute("aria-checked", "true");
      await user.click(screen.getByRole("button", { name: "Open in Crew" }));
      expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&view=dashboard&project=p-planner");
    } finally {
      vi.restoreAllMocks();
      vi.unstubAllGlobals();
    }
  });

  it("syncs project selection between Capacity and Coverage via ProjectChip even when first project is non-git, and covers Capacity/Coverage edge states", async () => {
    const notes = { id: "p-notes", name: "plain-notes", trusted: true, is_git: false, path: "/fixture/notes" } as Project;
    useWorkspace.setState({ projects: { data: [notes, planner], loading: false, error: null } });

    const capByProject: Record<string, { status: number; body: unknown }> = {
      "p-notes": { status: 500, body: { code: "boom", message: "Capacity store unavailable." } },
      "p-planner": {
        status: 200,
        body: {
          project: "p-planner",
          waiting: 10,
          limit: 8,
          sampling: "off",
          pause_enabled: true,
          settings_saved: true,
          paused: null,
          plan: [],
          held: [],
          picked: [],
        } satisfies CapacityState,
      },
    };
    const covByProject: Record<string, ReviewCoverage> = {
      "p-notes": {
        project: "p-notes",
        began_unix: 1_790_000_000,
        as_of_unix: 1_793_984_400,
        merges: 0,
        not_measured_merges: 2,
        agent_lines: 0,
        reviewed_lines: 0,
        in_queue_lines: 0,
        areas: [],
        engines: [],
      },
      "p-planner": {
        project: "p-planner",
        began_unix: 1_790_000_000,
        as_of_unix: 1_793_984_400,
        merges: 3,
        not_measured_merges: 1,
        agent_lines: 200,
        reviewed_lines: 50,
        in_queue_lines: 50,
        areas: [
          { area: "core/api", merges: 3, agent_lines: 200, reviewed_lines: 50, in_queue_lines: 50, not_measured_merges: 2 },
          { area: "legacy/docs", merges: 0, agent_lines: 0, reviewed_lines: 0, in_queue_lines: 0, not_measured_merges: 3 },
        ],
        engines: [],
      },
    };
    const overdueHigh: AutopilotReviewItem = {
      task_id: "task-overdue",
      risk: "high",
      reasons: ["touches auth/"],
      merge_commit: "9be4410c0ffee0123456789abcdef0123456789a",
      before_commit: "f1a0c63c0ffee0123456789abcdef0123456789a",
      candidate: "crew/overdue-high",
      files: 1,
      lines: 10,
      merged_unix: 1_793_900_000,
      due_unix: 1_793_901_000,
      overdue: true,
      proof: {},
      not_verified: [],
      cost: {},
      watch: "green",
      needs_person: null,
      review_state: "pending",
    };
    const revertedHigh: AutopilotReviewItem = {
      ...overdueHigh,
      task_id: "task-reverted",
      candidate: "crew/reverted-high",
      review_state: "reverted",
    };
    let reviewItems: AutopilotReviewItem[] = [overdueHigh, revertedHigh];

    const realFetch = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.startsWith("/api/projects")) return new Response(JSON.stringify([notes, planner]), { status: 200 });
      if (url.startsWith("/api/crew/capacity/coverage?")) {
        const proj = new URL(url, "http://x").searchParams.get("project") ?? "p-notes";
        return new Response(JSON.stringify(covByProject[proj] ?? covByProject["p-notes"]), { status: 200 });
      }
      if (url.startsWith("/api/crew/capacity?")) {
        const proj = new URL(url, "http://x").searchParams.get("project") ?? "p-notes";
        const ans = capByProject[proj]!;
        return new Response(JSON.stringify(ans.body), { status: ans.status });
      }
      if (url.startsWith("/api/crew/autopilot/review")) {
        return new Response(JSON.stringify({ items: reviewItems, total: reviewItems.length, next_offset: null, waiting_elsewhere: [], now_unix: 1_793_905_000 }), { status: 200 });
      }
      return realFetch(input, init);
    }));

    try {
      mock.reset("crew-capacity");
      const user = userEvent.setup();
      useCrewPanelFocus.getState().ask("capacity");
      render(<CrewPanelTab />);

      // Capacity error while review queue succeeds: both ErrorState and High cards render; reverted High item excluded
      const capPanel = await screen.findByRole("region", { name: "Review capacity" });
      expect(await within(capPanel).findByRole("alert")).toHaveTextContent("Can’t read review capacity");
      expect(within(capPanel).getByText("crew/overdue-high")).toBeVisible();
      expect(within(capPanel).getByText("Overdue")).toBeVisible();
      expect(within(capPanel).queryByText("crew/reverted-high")).toBeNull();

      // Switch to p-planner via ProjectChip (also tests defensive waiting > limit -> "over")
      await user.click(within(capPanel).getByRole("button", { name: /plain-notes/ }));
      await user.click(await screen.findByRole("menuitem", { name: "orbyn-planner" }));
      expect(await screen.findByText("Within your review limit")).toBeVisible();
      const updatedCapPanel = screen.getByRole("region", { name: "Review capacity" });
      expect(within(updatedCapPanel).getByText(/10 changes are waiting, over your limit of 8/)).toBeVisible();

      // Switch to Coverage: inherits p-planner, checks area.not_measured_merges > 0 and area.agent_lines === 0
      await user.click(screen.getByRole("tab", { name: "Coverage" }));
      const covPanel = await screen.findByRole("region", { name: "Review coverage" });
      expect(await within(covPanel).findByText("200 agent or unconfirmed lines · 75% not read")).toBeVisible();
      expect(within(covPanel).getByText(/3 merges · 2 merges Not\smeasured/)).toBeVisible();
      expect(within(covPanel).getByText("legacy/docs")).toBeVisible();
      expect(within(covPanel).getByText(/3 merges Not\smeasured/)).toBeVisible();
      expect(within(covPanel).getByRole("link", { name: "Open in Crew" })).toHaveAttribute("href", "#/settings/crew/capacity/coverage?repo=p-planner");

      // Switch Coverage back to non-git p-notes: checks began_unix != null && agent_lines === 0 + header Open in Crew uses p-notes
      await user.click(within(covPanel).getByRole("button", { name: /orbyn-planner/ }));
      await user.click(await screen.findByRole("menuitem", { name: "plain-notes" }));
      expect(await screen.findByText("No agent-written lines are recorded yet")).toBeVisible();
      const updatedCovPanel = screen.getByRole("region", { name: "Review coverage" });
      expect(within(updatedCovPanel).getByText(/since recording began has lines to count/)).toBeVisible();
      await user.click(screen.getByRole("button", { name: "Open in Crew" }));
      expect(window.location.hash).toBe("#/settings/crew/capacity/coverage?repo=p-notes");

      // Empty High items note when queue has no pending High item
      reviewItems = [revertedHigh];
      await user.click(screen.getByRole("tab", { name: "Capacity" }));
      expect(await screen.findByText("No High-risk changes are waiting for review.")).toBeVisible();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
