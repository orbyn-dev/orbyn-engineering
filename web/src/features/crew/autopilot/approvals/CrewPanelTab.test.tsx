import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../generated/Project";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { CrewPanelTab } from "./CrewPanelTab";
import { useCrewPanelFocus } from "./crewPanelFocus";
import { useWatchFocus } from "./watchFocus";

const project = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;
let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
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

  it("shows Preview and Open in Crew in the body header, without a second visible Crew heading", () => {
    mock.reset("crew-background");
    render(<CrewPanelTab />);
    const body = screen.getByRole("region", { name: "Crew" });
    expect(within(body).getByText("Preview")).toBeVisible();
    expect(within(body).getByRole("button", { name: "Open in Crew" })).toBeVisible();
    expect(within(body).queryByText("Crew")).toBeNull();
    expect(body.querySelector(".cx-phd2 b")).toBeNull();
  });

  it("says there is no git project instead of reading crews", async () => {
    useWorkspace.setState({ projects: { data: [], loading: false, error: null } });
    render(<CrewPanelTab />);
    expect(await screen.findByText("No git project")).toBeVisible();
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
    expect(window.location.hash).toBe("#/crew/background");

    await user.click(screen.getByRole("button", { name: /^Fix failing CI/ }));
    expect(window.location.hash).toBe("#/crew/background");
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
    expect(window.location.hash).toBe("#/crew/background");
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

  it("switches between Background and Merge queue via click and arrow keys, and navigates Open in Crew + cards to #/crew/review/merge-queue", async () => {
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
    expect(window.location.hash).toBe("#/crew/review/merge-queue");

    window.location.hash = "";
    await user.click(within(queue).getByText("task-redirect").closest("button")!);
    expect(window.location.hash).toBe("#/crew/review/merge-queue");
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
});
