import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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

const initialInnerHeight = window.innerHeight;

const rectOf = (left: number, top: number, width: number, height: number): DOMRect =>
  ({ x: left, y: top, left, top, width, height, right: left + width, bottom: top + height, toJSON: () => ({}) }) as DOMRect;

async function withViewportZoom(scale: number, innerHeight: number, run: () => Promise<void>) {
  const prevZoom = document.documentElement.style.getPropertyValue("zoom");
  const prevHeight = window.innerHeight;
  document.documentElement.style.setProperty("zoom", String(scale));
  Object.defineProperty(window, "innerHeight", { configurable: true, value: innerHeight });
  try {
    await run();
  } finally {
    if (prevZoom) document.documentElement.style.setProperty("zoom", prevZoom);
    else document.documentElement.style.removeProperty("zoom");
    Object.defineProperty(window, "innerHeight", { configurable: true, value: prevHeight });
  }
}

beforeEach(() => {
  window.location.hash = "#/crew/activity";
  useConnection.setState({ crewPreview: true, remote: false });
  useUi.setState({ botAnimations: false });
  useBotSessionFocus.getState().clear();
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({ threads: { "t-poll": thread("2026-11-08T10:00:00Z") }, projects: { data: [project], error: null, loading: false } });
});

afterEach(() => {
  document.documentElement.style.removeProperty("zoom");
  Object.defineProperty(window, "innerHeight", { configurable: true, value: initialInnerHeight });
  vi.restoreAllMocks();
});

describe("Activity records across polling", () => {
  it("keeps one Project records receipt list with stable rows, retries a failed maintenance read, and has no duplicate-key error over repeated polls", async () => {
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
    const initial = await screen.findByRole("region", { name: "Project records" });
    const rows = within(initial).getAllByRole("listitem").length;
    expect(rows).toBe(6);
    expect(initial.querySelectorAll("details")).toHaveLength(0);
    const featureHealth = initial.querySelector("[data-record='feature-health']") as HTMLElement; expect(await within(featureHealth).findByRole("alert")).toHaveTextContent("Could not refresh feature health.");
    fireEvent.click(within(featureHealth).getByRole("button", { name: "Retry" }));
    expect(await within(initial).findByText(/Watcher paused · Evidence preserved/)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Open feature health detail" }));
    await screen.findByRole("region", { name: "Continuous Feature Maintenance" });
    fireEvent.click(screen.getByRole("button", { name: "Back to Activity" }));
    // A pending refresh must not reclaim focus after the person has moved on.
    const reviewer = screen.getByRole("button", { name: "Reviewer" });
    reviewer.focus();
    expect(await screen.findByRole("region", { name: "Project records" })).toBeVisible();
    await screen.findByRole("button", { name: "Open feature health detail" });
    expect(reviewer).toHaveFocus();
    expect(await within(screen.getByRole("region", { name: "Project records" })).findByText(/1 blocker · 1 challenged decision · 1 approval needed/)).toBeVisible();
    expect(screen.getAllByRole("region", { name: "Project records" })).toHaveLength(1);

    // Each workspace refresh re-renders Activity; those repeated polls must not duplicate the record list.
    for (let wave = 1; wave <= 8; wave++) {
      await act(async () => {
        useWorkspace.setState({ threads: { "t-poll": thread(`2026-11-08T10:${String(wave).padStart(2, "0")}:00Z`) } });
        await Promise.resolve();
      });
      await waitFor(() => expect(screen.queryByText(/Updating activity/)).toBeNull());
      await act(async () => { await Promise.resolve(); });
      expect(screen.getAllByRole("region", { name: "Project records" })).toHaveLength(1);
      expect(within(screen.getByRole("region", { name: "Project records" })).getAllByRole("listitem")).toHaveLength(rows);
    }

    const sameKey = errors.filter((args) => args.some((arg) => typeof arg === "string" && /same key/i.test(arg)));
    expect(sameKey).toEqual([]);
  });

  it("opens a receipt destination and Back restores Activity with All and the previous scroll", async () => {
    const user = userEvent.setup(); const mock = installMockFetch(); mock.reset("crew");
    render(<CrewActivityTab project={project} bgRead={null} />);
    const records = await screen.findByRole("region", { name: "Project records" });
    await within(records).findByText(/Watcher paused · Evidence preserved/);
    const body = records.closest(".ch-body") as HTMLElement; body.scrollTop = 120;
    const opener = () => screen.getByRole("button", { name: "Open feature health detail" });
    opener().focus();
    await user.keyboard("{Enter}");
    const destination = await screen.findByRole("region", { name: "Feature health record" });
    expect(within(destination).getByRole("heading", { name: "Feature health" })).toBeVisible(); expect(await within(destination).findByText("Continuous Feature Maintenance")).toBeVisible();
    expect(body.scrollTop).toBe(0);
    expect(within(destination).getByRole("button", { name: "Back to Activity" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("region", { name: "Project records" })).toBeVisible(); expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
    await waitFor(() => expect(opener()).toHaveFocus());
    expect(body.scrollTop).toBe(120);
  });

  it("opens a bound decision from Feature health via keyboard and returns focus to the originating feature and Activity", async () => {
    const user = userEvent.setup(); const mock = installMockFetch(); mock.reset("crew");
    render(<CrewActivityTab project={project} bgRead={null} />);
    const records = await screen.findByRole("region", { name: "Project records" });
    await within(records).findByText(/Watcher paused · Evidence preserved/);
    const body = records.closest(".ch-body") as HTMLElement; body.scrollTop = 90;
    const opener = () => screen.getByRole("button", { name: "Open feature health detail" });
    await user.click(opener());
    const destination = await screen.findByRole("region", { name: "Feature health record" });
    await within(destination).findByText("Preferences survive restart");

    const rows = within(destination).getAllByRole("listitem");
    expect(within(rows[0]!).getByRole("button", { name: "View bound decision: Preferences survive restart" })).toBeVisible();
    expect(within(rows[1]!).queryByRole("button", { name: /^View bound decision/ })).toBeNull();
    expect(within(rows[2]!).queryByRole("button", { name: /^View bound decision/ })).toBeNull();
    const pausedDecisionButton = within(rows[3]!).getByRole("button", { name: "View bound decision: Smoke test passed" });
    expect(pausedDecisionButton).toBeVisible();

    pausedDecisionButton.focus();
    await user.keyboard("{Enter}");
    const decisionRegion = await screen.findByRole("region", { name: "Bound decision for Smoke test passed" });
    expect(within(decisionRegion).getByRole("button", { name: "Back to Feature health" })).toHaveFocus();
    expect(await within(decisionRegion).findByText("Theme rule")).toBeVisible();
    expect(within(decisionRegion).getByText("Persist workspace theme preference across restarts.")).toBeVisible();

    await user.keyboard("{Enter}");
    const returned = await screen.findByRole("region", { name: "Feature health record" });
    const returnedRows = within(returned).getAllByRole("listitem");
    expect(within(returnedRows[3]!).getByRole("button", { name: "View bound decision: Smoke test passed" })).toHaveFocus();
    expect(within(returnedRows[3]!).getByRole("button", { name: "Resume watcher: Smoke test passed" })).toBeVisible();

    await user.click(within(returned).getByRole("button", { name: "Back to Activity" }));
    expect(await screen.findByRole("region", { name: "Project records" })).toBeVisible();
    expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
    await waitFor(() => expect(opener()).toHaveFocus());
    expect(body.scrollTop).toBe(90);
  });

  it("reveals Open feature health detail after returning from Feature health when sibling records expand afterward and push it below the viewport", async () => {
    const user = userEvent.setup();
    const mock = installMockFetch();
    mock.reset("crew");
    const baseFetch = globalThis.fetch;
    let holdContinuity = false;
    let continuitySettled = false;
    let releaseContinuity!: () => void;
    const continuityGate = new Promise<void>((resolve) => { releaseContinuity = resolve; });
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      if (holdContinuity && (init?.method ?? "GET") === "GET" && input === "/api/crew/projects/p-app/continuity") {
        await continuityGate;
        continuitySettled = true;
      }
      return baseFetch(input, init);
    }));

    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    const origRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.getAttribute("aria-label") === "Open feature health detail") {
        return continuitySettled ? rectOf(236.5, 900.69, 57.5, 30) : rectOf(236.5, 750, 57.5, 30);
      }
      return origRect.call(this);
    });

    await withViewportZoom(1.25, 844, async () => {
      render(<CrewActivityTab project={project} bgRead={null} />);
      const opener = () => screen.getByRole("button", { name: "Open feature health detail" });
      await screen.findByText(/Watcher paused · Evidence preserved/);
      await user.click(opener());
      const destination = await screen.findByRole("region", { name: "Feature health record" });
      await within(destination).findByText("Smoke test passed");

      await user.click(within(destination).getByRole("button", { name: "View bound decision: Smoke test passed" }));
      const decisionRegion = await screen.findByRole("region", { name: "Bound decision for Smoke test passed" });
      await user.click(within(decisionRegion).getByRole("button", { name: "Back to Feature health" }));
      await screen.findByRole("region", { name: "Feature health record" });

      holdContinuity = true;
      scrollIntoView.mockClear();
      await user.click(screen.getByRole("button", { name: "Back to Activity" }));

      await waitFor(() => expect(opener()).toHaveFocus());
      expect(scrollIntoView).not.toHaveBeenCalled();

      await act(async () => { releaseContinuity(); });
      expect(await screen.findByText(/Builder paused after a provider disconnect/)).toBeVisible();
      expect(opener()).toHaveFocus();
      await waitFor(() => expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" }));
    });
  });

  it("reveals Open feature health detail on container resize clipping its bottom edge, and stops observing on PageDown or wheel", async () => {
    const user = userEvent.setup();
    const mock = installMockFetch();
    mock.reset("crew");
    const baseFetch = globalThis.fetch;
    let holdContinuity = false;
    let releaseContinuity!: () => void;
    let continuityGate = new Promise<void>((resolve) => { releaseContinuity = resolve; });
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      if (holdContinuity && (init?.method ?? "GET") === "GET" && input === "/api/crew/projects/p-app/continuity") {
        await continuityGate;
      }
      return baseFetch(input, init);
    }));

    const activeObservers = new Set<ResizeObserverCallback>();
    class MockResizeObserver {
      private readonly cb: ResizeObserverCallback;
      constructor(cb: ResizeObserverCallback) { this.cb = cb; }
      observe() { activeObservers.add(this.cb); }
      unobserve() {}
      disconnect() { activeObservers.delete(this.cb); }
    }
    vi.stubGlobal("ResizeObserver", MockResizeObserver);

    let clippedBottom = false;
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    const origRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.getAttribute("aria-label") === "Open feature health detail") {
        return clippedBottom ? rectOf(236.5, 819.91, 57.5, 30) : rectOf(236.5, 750, 57.5, 30);
      }
      return origRect.call(this);
    });

    await withViewportZoom(1.25, 844, async () => {
      const view = render(<CrewActivityTab project={project} bgRead={null} />);
      const opener = () => screen.getByRole("button", { name: "Open feature health detail" });
      await screen.findByText(/Watcher paused · Evidence preserved/);
      await user.click(opener());
      await screen.findByRole("region", { name: "Feature health record" });

      holdContinuity = true;
      scrollIntoView.mockClear();
      await user.click(screen.getByRole("button", { name: "Back to Activity" }));
      await waitFor(() => expect(opener()).toHaveFocus());
      expect(scrollIntoView).not.toHaveBeenCalled();

      // Sibling continuity is still pending, so observers stay active regardless of test runner latency.
      clippedBottom = true;
      await act(async () => {
        for (const cb of [...activeObservers]) cb([], {} as ResizeObserver);
      });
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });

      // Keyboard scroll (PageDown) disarms observers before subsequent layout shifts.
      scrollIntoView.mockClear();
      fireEvent.keyDown(window, { key: "PageDown" });
      expect(activeObservers.size).toBe(0);
      await act(async () => { releaseContinuity(); });
      expect(await screen.findByText(/Builder paused after a provider disconnect/)).toBeVisible();
      expect(scrollIntoView).not.toHaveBeenCalled();

      // Wheel scroll intent also disarms observers.
      clippedBottom = false;
      continuityGate = new Promise<void>((resolve) => { releaseContinuity = resolve; });
      await user.click(opener());
      await screen.findByRole("region", { name: "Feature health record" });
      scrollIntoView.mockClear();
      await user.click(screen.getByRole("button", { name: "Back to Activity" }));
      await waitFor(() => expect(opener()).toHaveFocus());
      fireEvent.wheel(window);
      expect(activeObservers.size).toBe(0);
      clippedBottom = true;
      await act(async () => { releaseContinuity(); });
      expect(await screen.findByText(/Builder paused after a provider disconnect/)).toBeVisible();
      expect(scrollIntoView).not.toHaveBeenCalled();
      view.unmount();
    });
  });

  it("does not scroll again when focus moves away before delayed sibling records finish loading", async () => {
    const user = userEvent.setup();
    const mock = installMockFetch();
    mock.reset("crew");
    const baseFetch = globalThis.fetch;
    let holdContinuity = false;
    let continuitySettled = false;
    let releaseContinuity!: () => void;
    const continuityGate = new Promise<void>((resolve) => { releaseContinuity = resolve; });
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      if (holdContinuity && (init?.method ?? "GET") === "GET" && input === "/api/crew/projects/p-app/continuity") {
        await continuityGate;
        continuitySettled = true;
      }
      return baseFetch(input, init);
    }));

    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    const origRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.getAttribute("aria-label") === "Open feature health detail") {
        return continuitySettled ? rectOf(236.5, 900.69, 57.5, 30) : rectOf(236.5, 750, 57.5, 30);
      }
      return origRect.call(this);
    });

    await withViewportZoom(1.25, 844, async () => {
      render(<CrewActivityTab project={project} bgRead={null} />);
      const opener = () => screen.getByRole("button", { name: "Open feature health detail" });
      await screen.findByText(/Watcher paused · Evidence preserved/);
      await user.click(opener());
      await screen.findByRole("region", { name: "Feature health record" });

      holdContinuity = true;
      scrollIntoView.mockClear();
      await user.click(screen.getByRole("button", { name: "Back to Activity" }));
      await waitFor(() => expect(opener()).toHaveFocus());

      const reviewer = screen.getByRole("button", { name: "Reviewer" });
      reviewer.focus();
      expect(reviewer).toHaveFocus();

      await act(async () => { releaseContinuity(); });
      expect(await screen.findByText(/Builder paused after a provider disconnect/)).toBeVisible();
      expect(reviewer).toHaveFocus();
      expect(scrollIntoView).not.toHaveBeenCalled();
    });
  });

  it("does not jump scroll for sibling returns inside the viewport, and reveals when clipped by a scroll ancestor", async () => {
    const user = userEvent.setup();
    const mock = installMockFetch();
    mock.reset("crew");

    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    let ancestorBottom = 844;
    const origRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("ch-body")) return rectOf(0, 0, 390, ancestorBottom);
      if (this.getAttribute("aria-label") === "Review while you were away") return rectOf(236.5, 200, 57.5, 30);
      if (this.getAttribute("aria-label") === "Open compare evidence detail") return rectOf(236.5, 520, 57.5, 30);
      return origRect.call(this);
    });

    await withViewportZoom(1.25, 844, async () => {
      render(<CrewActivityTab project={project} bgRead={null} />);
      const records = await screen.findByRole("region", { name: "Project records" });
      await within(records).findByText(/Watcher paused · Evidence preserved/);
      const body = records.closest(".ch-body") as HTMLElement;
      body.scrollTop = 120;

      const whileAwayOpener = () => screen.getByRole("button", { name: "Review while you were away" });
      await user.click(whileAwayOpener());
      await screen.findByRole("region", { name: "Return briefing record" });
      scrollIntoView.mockClear();
      await user.click(screen.getByRole("button", { name: "Back to Activity" }));
      await waitFor(() => expect(whileAwayOpener()).toHaveFocus());
      expect(scrollIntoView).not.toHaveBeenCalled();
      expect(body.scrollTop).toBe(120);

      // Now clip Open compare evidence detail below .ch-body even though it is within window.innerHeight.
      ancestorBottom = 500;
      const compareOpener = () => screen.getByRole("button", { name: "Open compare evidence detail" });
      await user.click(compareOpener());
      await screen.findByRole("region", { name: "Compare evidence record" });
      scrollIntoView.mockClear();
      await user.click(screen.getByRole("button", { name: "Back to Activity" }));
      await waitFor(() => expect(compareOpener()).toHaveFocus());
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
    });
  });
});
