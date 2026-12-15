import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import type { Route } from "../../product/state/route";
import { useConnection } from "../../product/state/connection";
import { useUi } from "../../product/state/ui";
import { installMockFetch } from "../../test-support";
import {
  clampTerminalHeight,
  readStoredTerminalHeight,
  TERMINAL_DEFAULT_HEIGHT,
  TERMINAL_HEIGHT_KEY,
  TERMINAL_MIN_HEIGHT,
  TerminalResizer,
  writeStoredTerminalHeight,
} from "./TerminalResizer";
import { useIdeMode } from "./ideModeStore";
import { IdeWorkspace } from "./IdeWorkspace";
import { controlsOf, fitAllTerminals, registerTerminal, terminalKey } from "../panels/terminal/terminalControls";
import { TerminalDrawerBody } from "../panels/terminal/TerminalDrawerBody";

const layoutState = { current: "wide" as "phone" | "small" | "medium" | "wide" | "xwide" };

vi.mock("../../lib/useLayout", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/useLayout")>();
  return {
    ...actual,
    useLayoutWidth: () => layoutState.current,
  };
});

vi.mock("../workspace", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../workspace")>();
  return {
    ...actual,
    Explorer: () => <div data-testid="mock-explorer">Explorer</div>,
  };
});

const xtermMocks = vi.hoisted(() => {
  class Terminal {
    cols = 80;
    rows = 24;
    options: Record<string, unknown>;
    cleared = 0;
    buffer = {
      active: {
        length: 0,
        baseY: 0,
        cursorY: 0,
        cursorX: 0,
        type: "normal",
        getLine: () => undefined,
      },
    };
    parser = { registerOscHandler: () => ({ dispose: () => undefined }) };
    constructor(options: Record<string, unknown>) {
      this.options = options;
    }
    attachCustomKeyEventHandler() {}
    loadAddon() {}
    open(el: HTMLElement) {
      const textarea = document.createElement("textarea");
      textarea.className = "xterm-helper-textarea";
      el.append(textarea);
    }
    onData() { return { dispose: () => undefined }; }
    onSelectionChange() { return { dispose: () => undefined }; }
    registerLinkProvider() { return { dispose: () => undefined }; }
    registerMarker() { return { line: 0, isDisposed: false }; }
    getSelection() { return ""; }
    getSelectionPosition() { return null; }
    clear() { this.cleared += 1; }
    write() {}
    dispose() {}
  }
  class FitAddon {
    static fits = 0;
    fit() { FitAddon.fits += 1; }
  }
  class SearchAddon {
    onDidChangeResults() { return { dispose: () => undefined }; }
    clearDecorations() {}
    findNext() {}
    findPrevious() {}
  }
  return { Terminal, FitAddon, SearchAddon };
});

vi.mock("@xterm/xterm", () => ({ Terminal: xtermMocks.Terminal }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: xtermMocks.FitAddon }));
vi.mock("@xterm/addon-search", () => ({ SearchAddon: xtermMocks.SearchAddon }));

class FakeSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  static instances: FakeSocket[] = [];
  readyState = FakeSocket.CONNECTING;
  binaryType = "blob";
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((ev: { data: string | ArrayBuffer }) => void) | null = null;
  constructor() { FakeSocket.instances.push(this); }
  send() {}
  close() { this.readyState = FakeSocket.CLOSED; }
  open() {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.();
  }
}

describe("TerminalResizer", () => {
  beforeEach(() => {
    window.localStorage.clear();
    layoutState.current = "wide";
    FakeSocket.instances = [];
    xtermMocks.FitAddon.fits = 0;
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("clamps heights and safely reads/writes localStorage", () => {
    expect(clampTerminalHeight(40)).toBe(TERMINAL_MIN_HEIGHT);
    expect(clampTerminalHeight(900, 600)).toBe(432);
    expect(clampTerminalHeight(Number.NaN)).toBe(TERMINAL_DEFAULT_HEIGHT);
    expect(readStoredTerminalHeight()).toBe(TERMINAL_DEFAULT_HEIGHT);

    writeStoredTerminalHeight(318.6);
    expect(window.localStorage.getItem(TERMINAL_HEIGHT_KEY)).toBe("319");
    expect(readStoredTerminalHeight()).toBe(319);

    window.localStorage.setItem(TERMINAL_HEIGHT_KEY, "bad");
    expect(readStoredTerminalHeight()).toBe(TERMINAL_DEFAULT_HEIGHT);

    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("denied"); });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("denied"); });
    expect(readStoredTerminalHeight()).toBe(TERMINAL_DEFAULT_HEIGHT);
    expect(() => writeStoredTerminalHeight(280)).not.toThrow();
  });

  it("supports pointer dragging, keyboard increments, Home/End, Enter, and double-click reset", () => {
    const onResize = vi.fn();
    const onCommit = vi.fn();
    const onReset = vi.fn();

    const { rerender } = render(
      <TerminalResizer height={240} min={120} max={500} onResize={onResize} onCommit={onCommit} onReset={onReset} />,
    );
    const sep = screen.getByRole("separator", { name: "Resize terminal" });
    expect(sep).toHaveAttribute("aria-orientation", "horizontal");
    expect(sep).toHaveAttribute("aria-valuemin", "120");
    expect(sep).toHaveAttribute("aria-valuemax", "500");
    expect(sep).toHaveAttribute("aria-valuenow", "240");

    fireEvent.pointerDown(sep, { pointerId: 1, pointerType: "mouse", button: 0, clientY: 300 });
    expect(sep).toHaveAttribute("data-dragging", "true");
    fireEvent.pointerMove(sep, { pointerId: 1, clientY: 220 });
    expect(onResize).toHaveBeenLastCalledWith(320);
    fireEvent.pointerUp(sep, { pointerId: 1, clientY: 220 });
    expect(sep).not.toHaveAttribute("data-dragging");
    expect(onCommit).toHaveBeenLastCalledWith(320);

    rerender(
      <TerminalResizer height={320} min={120} max={500} onResize={onResize} onCommit={onCommit} onReset={onReset} />,
    );
    fireEvent.keyDown(sep, { key: "ArrowUp" });
    expect(onResize).toHaveBeenLastCalledWith(336);
    expect(onCommit).toHaveBeenLastCalledWith(336);

    fireEvent.keyDown(sep, { key: "ArrowDown", shiftKey: true });
    expect(onResize).toHaveBeenLastCalledWith(272);

    fireEvent.keyDown(sep, { key: "Home" });
    expect(onCommit).toHaveBeenLastCalledWith(120);
    fireEvent.keyDown(sep, { key: "End" });
    expect(onCommit).toHaveBeenLastCalledWith(500);

    fireEvent.keyDown(sep, { key: "Enter" });
    fireEvent.doubleClick(sep);
    expect(onReset).toHaveBeenCalledTimes(2);
  });

  it("fits all registered terminals via fitAllTerminals()", () => {
    const fitA = vi.fn();
    const fitB = vi.fn();
    const stopA = registerTerminal("t:a", { clear: vi.fn(), fit: fitA, write: vi.fn(), interrupt: vi.fn(), output: () => "", find: vi.fn(), onResults: () => () => undefined });
    const stopB = registerTerminal("t:b", { clear: vi.fn(), fit: fitB, write: vi.fn(), interrupt: vi.fn(), output: () => "", find: vi.fn(), onResults: () => () => undefined });
    fitAllTerminals();
    expect(fitA).toHaveBeenCalledTimes(1);
    expect(fitB).toHaveBeenCalledTimes(1);
    stopA();
    stopB();
  });

  it("resizes and persists terminal height inside IdeWorkspace and triggers terminal fit", () => {
    const mock: MockApi = installMockFetch();
    mock.terminals.seed("t-1", []);
    vi.stubGlobal("WebSocket", FakeSocket);
    const fit = vi.fn();
    const stop = registerTerminal(terminalKey("t-1", undefined), {
      clear: vi.fn(),
      fit,
      write: vi.fn(),
      interrupt: vi.fn(),
      output: () => "",
      find: vi.fn(),
      onResults: () => () => undefined,
    });
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      frames.push(cb);
      return frames.length;
    });
    vi.stubGlobal("cancelAnimationFrame", () => undefined);

    useIdeMode.setState({ localMode: "ide", localDock: "docked" });
    useUi.setState({ panelTabOrder: ["diff"], panelTab: "diff", panelOpen: false });
    const route: Route = { name: "thread", id: "t-1" };

    render(
      <IdeWorkspace active route={route} dock="docked" onToggleDock={() => undefined}>
        <main id="main">Thread</main>
      </IdeWorkspace>,
    );

    const sep = screen.getByRole("separator", { name: "Resize terminal" });
    const pane = screen.getByRole("region", { name: "Terminal" });
    expect(pane).toHaveStyle({ height: "240px", flexBasis: "240px" });

    fireEvent.keyDown(sep, { key: "ArrowUp", shiftKey: true });
    expect(pane).toHaveStyle({ height: "288px", flexBasis: "288px" });
    expect(window.localStorage.getItem(TERMINAL_HEIGHT_KEY)).toBe("288");

    act(() => {
      for (const cb of frames.splice(0)) cb(0);
    });
    expect(fit).toHaveBeenCalled();

    fireEvent.doubleClick(sep);
    expect(pane).toHaveStyle({ height: "240px", flexBasis: "240px" });
    expect(window.localStorage.getItem(TERMINAL_HEIGHT_KEY)).toBe("240");
    stop();
  });

  it("portals connection status into the single 36px header bar in embedded mode, clears and splits via Terminal menu, and restores .panel-bar on split", async () => {
    const mock: MockApi = installMockFetch();
    mock.terminals.seed("th", [
      { id: "main", thread_id: "th", title: "Terminal", group: "main", direction: null, alive: true, exit_code: null, clients: 1, script: null, created_at: new Date().toISOString() },
    ]);
    vi.stubGlobal("WebSocket", FakeSocket);
    useConnection.setState({ offline: false, serviceDown: false });
    const user = userEvent.setup();

    render(<TerminalDrawerBody threadId="th" embedded onClose={() => undefined} />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Terminal menu" })).toBeEnabled());
    await waitFor(() => expect(FakeSocket.instances.length).toBeGreaterThanOrEqual(1));
    await waitFor(() => expect(controlsOf(terminalKey("th", undefined))).toBeDefined());

    const head = document.querySelector(".term-head")!;
    expect(head.querySelector(".term-head-label")).toHaveTextContent("Terminal");
    expect(head.querySelector(".term-conn-pill .term-conn-text")).toHaveTextContent("Connecting");
    expect(screen.getByRole("button", { name: "Toggle command bar" })).toHaveAttribute("aria-pressed", "false");
    expect(document.querySelector(".terminal-panel .panel-bar")).toBeNull();

    act(() => FakeSocket.instances.at(-1)!.open());
    expect(head.querySelector(".term-conn-pill")).toHaveAttribute("data-state", "open");
    expect(head.querySelector(".term-conn-pill .term-conn-text")).toHaveTextContent("Connected");
    expect(screen.queryByRole("button", { name: "Add selection" })).toBeNull();
    expect(document.querySelector(".term-input")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Toggle command bar" }));
    expect(screen.getByRole("button", { name: "Hide command bar" })).toHaveAttribute("aria-pressed", "true");
    expect(document.querySelector(".term-input")).not.toBeNull();

    const clearSpy = vi.spyOn(controlsOf(terminalKey("th", undefined))!, "clear");
    await user.click(screen.getByRole("button", { name: "Terminal menu" }));
    await user.click(await screen.findByRole("menuitem", { name: "Clear output" }));
    expect(clearSpy).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "Terminal menu" }));
    await user.click(await screen.findByRole("menuitem", { name: "Split right" }));
    await waitFor(() => expect(document.querySelectorAll(".terminal-panel .panel-bar")).toHaveLength(2));
    expect(head.querySelector(".term-head-status")?.childElementCount).toBe(0);
  });
});
