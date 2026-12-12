import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { DEFAULT_SIDEBAR_WIDTH, useUi } from "../state/ui";
import { useSidebarWidth, WINDOWS_SIDEBAR_WIDTH } from "./sidebarWidth";

afterEach(() => {
  delete document.documentElement.dataset.windowFrame;
  useUi.setState({ sidebarWidth: DEFAULT_SIDEBAR_WIDTH, sidebarWidthCustom: false });
});

it("widens only the default width, and only in the Windows frame", async () => {
  const { result } = renderHook(() => useSidebarWidth());
  expect(result.current).toBe(DEFAULT_SIDEBAR_WIDTH);
  act(() => { document.documentElement.dataset.windowFrame = "windows"; });
  await waitFor(() => expect(result.current).toBe(WINDOWS_SIDEBAR_WIDTH));
  act(() => useUi.setState({ sidebarWidth: 300 }));
  expect(result.current).toBe(300);
});

it("keeps an explicit 224px choice on Windows and restores the frame default on reset", async () => {
  document.documentElement.dataset.windowFrame = "windows";
  const { result } = renderHook(() => useSidebarWidth());
  expect(result.current).toBe(WINDOWS_SIDEBAR_WIDTH);

  act(() => useUi.getState().setSidebarWidth(DEFAULT_SIDEBAR_WIDTH));
  expect(result.current).toBe(DEFAULT_SIDEBAR_WIDTH);

  act(() => useUi.getState().resetSidebarWidth());
  expect(result.current).toBe(WINDOWS_SIDEBAR_WIDTH);

  act(() => { delete document.documentElement.dataset.windowFrame; });
  await waitFor(() => expect(result.current).toBe(DEFAULT_SIDEBAR_WIDTH));
});
