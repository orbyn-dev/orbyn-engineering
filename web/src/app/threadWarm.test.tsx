import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setReposApi } from "../features/repos";
import { coolAllThreads, useThreadLogs } from "../product/state/threadLogs";
import { useUi } from "../product/state/ui";
import { installMockFetch } from "../test-support";
import "./routeScreens.test-support";
import { App } from "./App";

const TARGET = "Explain how the event log resumes";
const eventReads = (id: string) =>
  vi.mocked(fetch).mock.calls.filter(([url]) => String(url).startsWith(`/api/threads/${id}/events`));

beforeEach(() => {
  installMockFetch();
  useUi.setState({ projectFolders: true });
  useUi.getState().setPrefs({ welcomeDone: true });
  window.location.hash = "#/threads/t-approval";
});
afterEach(() => coolAllThreads());

describe("thread-switch: the first switch finds the thread already read", () => {
  it("thread-switch: hovering a sidebar row starts its log read once, however often the pointer comes back", async () => {
    const user = userEvent.setup();
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const row = await within(nav).findByRole("link", { name: new RegExp(TARGET) });
    expect(eventReads("t-done")).toHaveLength(0);
    await user.hover(row);
    await user.unhover(row);
    await user.hover(row);
    await waitFor(() => expect(useThreadLogs.getState().logs["t-done"]?.items.length ?? 0).toBeGreaterThan(0));
    expect(eventReads("t-done")).toHaveLength(1);
  });

  it("thread-switch: the click shows the held rows at once, with no loading frame in between", async () => {
    const user = userEvent.setup();
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const row = await within(nav).findByRole("link", { name: new RegExp(TARGET) });
    await user.hover(row);
    await waitFor(() => expect(useThreadLogs.getState().logs["t-done"]?.items.length ?? 0).toBeGreaterThan(0));
    const seen: boolean[] = [];
    const watch = new MutationObserver(() => seen.push(screen.queryByText("Loading messages") !== null));
    watch.observe(document.body, { childList: true, subtree: true });
    await user.click(row);
    await waitFor(() => expect(screen.getByRole("heading", { name: TARGET })).toBeInTheDocument());
    watch.disconnect();
    expect(seen).not.toContain(true);
    expect(within(screen.getByRole("log", { name: "Thread messages" })).queryAllByText(/.+/).length).toBeGreaterThan(0);
  });

  it("thread-switch: a thread whose log is already held is not read again ahead of the click", async () => {
    const user = userEvent.setup();
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const row = await within(nav).findByRole("link", { name: new RegExp(TARGET) });
    await user.hover(row);
    await waitFor(() => expect(useThreadLogs.getState().logs["t-done"]?.lastSeq ?? 0).toBeGreaterThan(0));
    coolAllThreads();
    const before = eventReads("t-done").length;
    await user.unhover(row);
    await user.hover(row);
    expect(eventReads("t-done")).toHaveLength(before);
  });

  it("thread-switch: keeps document panel-motion steady and deduplicates /repos across thread-header readers", async () => {
    // The general mock returns 404 for thread repositories, which caches a feature-off
    // answer. Exercise the real shared HTTP reader against a service offering the route.
    setReposApi(null);
    const through = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (input === "/api/threads/t-approval/repos" || input === "/api/threads/t-done/repos") {
        return Response.json([]);
      }
      return through(input, init);
    });
    const user = userEvent.setup();
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    await waitFor(() => expect(document.documentElement.dataset.panelMotion).toBe("on"));
    const observed: Array<string | undefined> = [];
    const watch = new MutationObserver(() => observed.push(document.documentElement.dataset.panelMotion));
    watch.observe(document.documentElement, { attributes: true, attributeFilter: ["data-panel-motion"] });
    const before = vi.mocked(fetch).mock.calls.filter(([url]) => url === "/api/threads/t-done/repos").length;
    const row = await within(nav).findByRole("link", { name: new RegExp(TARGET) });
    await user.click(row);
    await waitFor(() => expect(screen.getByRole("heading", { name: TARGET })).toBeInTheDocument());
    watch.disconnect();
    expect(observed).not.toContain("off");
    const reposReads = vi.mocked(fetch).mock.calls.filter(([url]) => url === "/api/threads/t-done/repos").length - before;
    expect(reposReads).toBe(1);
  });
});
