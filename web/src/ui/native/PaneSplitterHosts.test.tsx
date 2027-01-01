import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState, type CSSProperties } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Shell } from "../../app/shell/Shell";
import {
  clampThreadDockWidth, maxThreadDockWidth, readStoredThreadDockWidth,
  THREAD_DOCK_DEFAULT_WIDTH, THREAD_DOCK_MIN_WIDTH, writeStoredThreadDockWidth,
} from "../../features/ide/chrome/chromeTypes";
import { useIdeMode } from "../../features/ide/ideModeStore";
import { TERMINAL_DEFAULT_HEIGHT, TERMINAL_MIN_HEIGHT, TerminalResizer } from "../../features/ide/terminal/TerminalResizer";
import {
  clampSidebarWidth, clampSplitRatio, readStoredSidebarWidth, readStoredSplitRatio,
  SIDEBAR_DEFAULT_WIDTH, SPLIT_DEFAULT_RATIO,
} from "../../features/ide/workbench/tabUtils";
import { SidebarRail } from "../../product/shell/SidebarRail";
import { DEFAULT_SIDEBAR_WIDTH, useUi } from "../../product/state/ui";
import { installMockFetch } from "../../test-support";

vi.mock("../../lib/useLayout", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/useLayout")>();
  return { ...actual, useLayoutWidth: () => "wide", useMediaQuery: (q: string) => !q.includes("max-width: 720px") };
});
vi.mock("../../app/shell/loading", () => ({ lastFull: 0, loadAll: vi.fn(() => Promise.resolve()), loadEngines: vi.fn(() => Promise.resolve()) }));
vi.mock("../../app/shell/dataRefresh", () => ({ startAppDataRefresh: () => () => undefined }));
vi.mock("../../app/shell/polling", () => ({ startShellPolling: () => () => undefined }));
vi.mock("../../app/shell/routes", () => ({ ScreenPainted: () => null, RouteView: () => <div data-testid="route-view" /> }));
vi.mock("../../features/voice", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../features/voice")>();
  return { ...actual, VoiceRuntime: () => null, LivePillCoordinator: () => null, FloatingVoicePill: () => null };
});
vi.mock("../../features/ide/IdeWorkspace", () => ({ IdeWorkspace: () => <div data-testid="ide-workspace" /> }));
vi.mock("../../features/ide/chrome/DockedThreadBar", () => ({ DockedThreadBar: () => null }));

const origInnerWidth = Object.getOwnPropertyDescriptor(window, "innerWidth");
const setInnerWidth = (w: number) => Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: w });
const expectAria = (el: HTMLElement, now: number, min: number, max: number, text = `${now} px`) => {
  expect(el).toHaveAttribute("aria-valuenow", String(now));
  expect(el).toHaveAttribute("aria-valuemin", String(min));
  expect(el).toHaveAttribute("aria-valuemax", String(max));
  expect(el).toHaveAttribute("aria-valuetext", text);
};

describe("PaneSplitter host contracts", () => {
  beforeEach(() => {
    localStorage.clear();
    useUi.setState({ sidebarWidth: DEFAULT_SIDEBAR_WIDTH, sidebarWidthCustom: false, ideIntegrated: false, palette: null, sidebarCollapsed: false });
    useIdeMode.setState({ localMode: "ade", localDock: "docked", narrowThreadActive: false });
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    document.documentElement.style.removeProperty("zoom");
    useUi.setState({ typography: { uiFont: "", uiSize: 16, chatSize: 16, codeFont: "", codeSize: 13, terminalSize: 12 } });
    if (origInnerWidth) Object.defineProperty(window, "innerWidth", origInnerWidth);
  });

  it("SidebarRail updates live ARIA values during drag, clamps bounds, syncs restored width, and resets on double-click", () => {
    useUi.setState({ sidebarWidth: 520 });
    const { container } = render(<div className="shell" style={{ "--sidebar-w": "224px" } as CSSProperties}><SidebarRail /></div>);
    const sep = screen.getByRole("separator", { name: "Resize sidebar" });
    expect(sep).toHaveAttribute("title", "Drag to resize");
    expectAria(sep, 420, 180, 420);

    act(() => useUi.getState().setSidebarWidth(240));
    expectAria(sep, 240, 180, 420);
    fireEvent.pointerDown(sep, { button: 0, pointerId: 1, clientX: 240 });
    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 100 });
    expectAria(sep, 180, 180, 420);
    expect(container.querySelector<HTMLElement>(".shell")!.style.getPropertyValue("--sidebar-w")).toBe("180px");
    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 520 });
    expectAria(sep, 420, 180, 420);
    fireEvent.pointerUp(sep, { pointerId: 1, clientX: 520 });
    expect(useUi.getState().sidebarWidth).toBe(420);
    fireEvent.doubleClick(sep);
    expectAria(sep, DEFAULT_SIDEBAR_WIDTH, 180, 420);
  });

  it("TerminalResizer exposes clamped ARIA values, handles containerHeight resizes, and resets via Enter/double-click", () => {
    const onCommit = vi.fn();
    function Harness({ initial, containerHeight }: { initial: number; containerHeight?: number }) {
      const [h, setH] = useState(initial);
      return <TerminalResizer height={h} min={TERMINAL_MIN_HEIGHT} containerHeight={containerHeight} onResize={setH} onCommit={onCommit} onReset={() => setH(TERMINAL_DEFAULT_HEIGHT)} />;
    }
    const { rerender } = render(<Harness initial={900} containerHeight={1000} />);
    const sep = screen.getByRole("separator", { name: "Resize terminal" });
    expectAria(sep, 720, 120, 720);
    rerender(<Harness initial={720} containerHeight={500} />);
    expectAria(sep, 360, 120, 360);
    fireEvent.keyDown(sep, { key: "Home" });
    expectAria(sep, 120, 120, 360);
    fireEvent.keyDown(sep, { key: "Enter" });
    expectAria(sep, TERMINAL_DEFAULT_HEIGHT, 120, 360);
    fireEvent.keyDown(sep, { key: "End" });
    expectAria(sep, 360, 120, 360);
    fireEvent.keyDown(sep, { key: "ArrowDown" });
    expectAria(sep, 344, 120, 360);
    fireEvent.keyDown(sep, { key: "ArrowUp", shiftKey: true });
    expectAria(sep, 360, 120, 360);
    fireEvent.pointerDown(sep, { button: 0, pointerId: 1, clientY: 200 });
    fireEvent.pointerMove(sep, { pointerId: 1, clientY: 280 });
    expectAria(sep, 280, 120, 360);
    fireEvent.pointerUp(sep, { pointerId: 1, clientY: 280 });
    fireEvent.doubleClick(sep);
    expectAria(sep, TERMINAL_DEFAULT_HEIGHT, 120, 360);
  });

  it("Shell docked chat clamps restored width, tracks window resize and uiSize bounds, updates live on drag/keys, and resets on double-click", async () => {
    installMockFetch();
    setInnerWidth(900);
    localStorage.setItem("orbyn.ide.threadDockWidth", "520");
    useIdeMode.setState({ localMode: "ide", localDock: "docked" });
    const { container } = render(<Shell />);
    const sep = await screen.findByRole("separator", { name: "Resize docked chat" });
    expectAria(sep, 450, THREAD_DOCK_MIN_WIDTH, 450);
    expect(container.querySelector(".ide-thread-pane")).toHaveStyle({ width: "450px" });

    act(() => { setInnerWidth(1200); window.dispatchEvent(new Event("resize")); });
    expectAria(sep, 520, THREAD_DOCK_MIN_WIDTH, 560);
    act(() => { setInnerWidth(800); window.dispatchEvent(new Event("resize")); });
    expectAria(sep, 400, THREAD_DOCK_MIN_WIDTH, 400);

    fireEvent.pointerDown(sep, { button: 0, pointerId: 1, clientX: 400 });
    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 450 });
    expectAria(sep, 350, THREAD_DOCK_MIN_WIDTH, 400);
    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 410 });
    expectAria(sep, 390, THREAD_DOCK_MIN_WIDTH, 400);
    fireEvent.pointerUp(sep, { pointerId: 1, clientX: 410 });
    fireEvent.keyDown(sep, { key: "ArrowLeft" });
    expectAria(sep, 400, THREAD_DOCK_MIN_WIDTH, 400);
    fireEvent.keyDown(sep, { key: "ArrowRight", shiftKey: true });
    expectAria(sep, 352, THREAD_DOCK_MIN_WIDTH, 400);
    fireEvent.keyDown(sep, { key: "ArrowRight", shiftKey: true });
    expectAria(sep, 304, THREAD_DOCK_MIN_WIDTH, 400);
    fireEvent.keyDown(sep, { key: "ArrowRight" });
    expectAria(sep, 300, THREAD_DOCK_MIN_WIDTH, 400);

    act(() => { setInnerWidth(1000); window.dispatchEvent(new Event("resize")); });
    expectAria(sep, 300, THREAD_DOCK_MIN_WIDTH, 500);
    act(() => { document.documentElement.style.zoom = "1.25"; useUi.setState({ typography: { ...useUi.getState().typography, uiSize: 20 } }); });
    expectAria(sep, 300, THREAD_DOCK_MIN_WIDTH, 400);

    fireEvent.doubleClick(sep);
    expectAria(sep, THREAD_DOCK_DEFAULT_WIDTH, THREAD_DOCK_MIN_WIDTH, 400);
  });

  it("enforces clamp and stored-value contracts across all pane hosts", () => {
    setInnerWidth(900);
    expect(maxThreadDockWidth()).toBe(450);
    expect(clampThreadDockWidth(600, 900)).toBe(450);
    expect(clampThreadDockWidth(600)).toBe(560);
    expect(clampThreadDockWidth(100)).toBe(300);
    writeStoredThreadDockWidth(600);
    expect(readStoredThreadDockWidth()).toBe(560);
    expect(clampSidebarWidth(90)).toBe(180);
    expect(clampSidebarWidth(900)).toBe(420);
    localStorage.setItem("orbyn.ide.sidebarWidth", "bad");
    expect(readStoredSidebarWidth()).toBe(SIDEBAR_DEFAULT_WIDTH);
    expect(clampSplitRatio(0.1)).toBe(0.25);
    expect(clampSplitRatio(0.95)).toBe(0.75);
    localStorage.setItem("orbyn.ide.splitRatio", "0.99");
    expect(readStoredSplitRatio()).toBe(0.75);
    localStorage.setItem("orbyn.ide.splitRatio", "bad");
    expect(readStoredSplitRatio()).toBe(SPLIT_DEFAULT_RATIO);
  });
});
