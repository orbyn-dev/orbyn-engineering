import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import { dataChanged } from "../../api/shell";
import { COALESCE_MS } from "../../lib/dataRefresh";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { FOCUS_FULL_AFTER_MS } from "../pollSchedule";
import "../routeScreens.test-support";
import { App } from "../App";

const setHidden = (hidden: boolean) => {
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  Object.defineProperty(document, "visibilityState", { configurable: true, get: () => (hidden ? "hidden" : "visible") });
};
const zeroArgCalls = (spy: { mock: { calls: unknown[][] } }) => spy.mock.calls.filter((args) => args.length === 0).length;

beforeEach(() => {
  installMockFetch();
  setHidden(false);
  window.location.hash = "#/home";
  useUi.setState({ projectFolders: true });
  useUi.getState().setPrefs({ welcomeDone: true });
});

afterEach(() => {
  setHidden(false);
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("App and Shell AWAKE wakeup consolidation", () => {
  it("coalesces burst focus and visibilitychange wakeups into a single refresh (fast and after >60s hidden)", async () => {
    render(<App />);
    await screen.findByRole("navigation", { name: "Workspace" });
    const infoSpy = vi.spyOn(api, "info").mockResolvedValue({} as never);
    const refreshAllSpy = vi.spyOn(useWorkspace.getState(), "refreshAll").mockResolvedValue(undefined);
    vi.useFakeTimers();

    for (const waitMs of [0, FOCUS_FULL_AFTER_MS + 1000]) {
      if (waitMs > 0) {
        act(() => { setHidden(true); document.dispatchEvent(new Event("visibilitychange")); });
        await act(async () => { await vi.advanceTimersByTimeAsync(waitMs); });
      }
      infoSpy.mockClear();
      refreshAllSpy.mockClear();
      act(() => {
        setHidden(false);
        document.dispatchEvent(new Event("visibilitychange"));
        window.dispatchEvent(new Event("focus"));
        window.dispatchEvent(new Event("focus"));
      });
      expect(refreshAllSpy).not.toHaveBeenCalled();
      const beforeFlush = zeroArgCalls(infoSpy);
      await act(async () => { await vi.advanceTimersByTimeAsync(COALESCE_MS + 10); });
      expect(zeroArgCalls(infoSpy)).toBe(beforeFlush + 1);
      expect(refreshAllSpy).toHaveBeenCalledTimes(1);
      if (waitMs > 0) expect(refreshAllSpy).toHaveBeenCalledWith({ quick: false });
    }
  });

  it("ignores EVERYTHING (*) SSE reconnects and swaps wakeup listeners cleanly on main <-> auxiliary hash changes", async () => {
    const { unmount } = render(<App />);
    await screen.findByRole("navigation", { name: "Workspace" });
    const infoSpy = vi.spyOn(api, "info").mockResolvedValue({} as never);
    const refreshAllSpy = vi.spyOn(useWorkspace.getState(), "refreshAll").mockResolvedValue(undefined);
    const refreshManagedSpy = vi.spyOn(useWorkspace.getState(), "refreshManaged").mockResolvedValue(undefined);
    vi.useFakeTimers();
    infoSpy.mockClear();
    refreshAllSpy.mockClear();
    refreshManagedSpy.mockClear();

    act(() => { dataChanged("*"); });
    await act(async () => { await vi.advanceTimersByTimeAsync(COALESCE_MS + 10); });
    expect(refreshManagedSpy).toHaveBeenCalledTimes(1);
    expect(infoSpy).not.toHaveBeenCalled();
    expect(refreshAllSpy).not.toHaveBeenCalled();

    // main -> auxiliary (#/menubar) uses direct focus listener; auxiliary -> main (#/home) returns to AWAKE bus.
    act(() => { window.location.hash = "#/menubar"; window.dispatchEvent(new HashChangeEvent("hashchange")); });
    act(() => { window.dispatchEvent(new Event("focus")); });
    expect(infoSpy).toHaveBeenCalledTimes(1);

    act(() => { window.location.hash = "#/home"; window.dispatchEvent(new HashChangeEvent("hashchange")); });
    infoSpy.mockClear();
    act(() => { window.dispatchEvent(new Event("focus")); window.dispatchEvent(new Event("focus")); });
    const beforeReturnFlush = zeroArgCalls(infoSpy);
    await act(async () => { await vi.advanceTimersByTimeAsync(COALESCE_MS + 10); });
    expect(zeroArgCalls(infoSpy)).toBe(beforeReturnFlush + 1);

    unmount();
    infoSpy.mockClear();
    refreshAllSpy.mockClear();
    act(() => { window.dispatchEvent(new Event("focus")); });
    await act(async () => { await vi.advanceTimersByTimeAsync(COALESCE_MS + 10); });
    expect(infoSpy).not.toHaveBeenCalled();
    expect(refreshAllSpy).not.toHaveBeenCalled();
  });
});
