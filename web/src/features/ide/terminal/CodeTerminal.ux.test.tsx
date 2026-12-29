import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TerminalInfo } from "../../../generated/TerminalInfo";
import { useUi } from "../../../product/state/ui";
import type { TerminalSearchControls } from "../../panels";
import type { CodeRoot } from "../api";
import { CodeTerminal } from "./CodeTerminal";
import { CodeTerminalView } from "./CodeTerminalView";

const mocks = vi.hoisted(() => {
  const shell: TerminalInfo = {
    id: "one",
    thread_id: "checkout",
    title: "one",
    group: "one",
    direction: null,
    alive: true,
    exit_code: null,
    clients: 1,
    script: null,
    created_at: "2026-01-01T00:00:00Z",
    cwd: "/workspace/app",
  };

  class FakeTerminal {
    static instances: FakeTerminal[] = [];
    cols = 80;
    rows = 24;
    options: Record<string, unknown>;
    pasted: string[] = [];
    cleared = 0;
    selection = "";
    keyHandler: ((event: KeyboardEvent) => boolean) | null = null;
    linkProviders: { provideLinks(row: number, cb: (links: unknown) => void): void }[] = [];
    lines: { text: string; wrapped: boolean }[] = [];
    buffer = {
      active: {
        type: "normal",
        length: 0,
        getLine: (row: number) => {
          const line = this.lines[row];
          return line
            ? {
                isWrapped: line.wrapped,
                getCell: (x: number) => ({ getWidth: () => 1, getChars: () => line.text.charAt(x) }),
                translateToString: (_trim?: boolean, from = 0) => line.text.slice(from),
              }
            : undefined;
        },
      },
    };
    constructor(options: Record<string, unknown>) {
      this.options = options;
      FakeTerminal.instances.push(this);
    }
    attachCustomKeyEventHandler(handler: (event: KeyboardEvent) => boolean) {
      this.keyHandler = handler;
    }
    loadAddon() {}
    open() {}
    onData() {
      return { dispose: () => undefined };
    }
    registerLinkProvider(provider: { provideLinks(row: number, cb: (links: unknown) => void): void }) {
      this.linkProviders.push(provider);
      return { dispose: () => undefined };
    }
    getSelection() {
      return this.selection;
    }
    selectAll() {}
    scrollPages() {}
    scrollToTop() {}
    scrollToBottom() {}
    paste(text: string) {
      this.pasted.push(text);
    }
    clear() {
      this.cleared += 1;
    }
    focus() {}
    write() {}
    dispose() {}
  }

  class FakeFitAddon {
    static instances: FakeFitAddon[] = [];
    fits = 0;
    constructor() {
      FakeFitAddon.instances.push(this);
    }
    fit() {
      this.fits += 1;
    }
  }

  class FakeSearchAddon {
    static instances: FakeSearchAddon[] = [];
    next: string[] = [];
    previous: string[] = [];
    cleared = 0;
    listener: ((results: { resultIndex: number; resultCount: number }) => void) | null = null;
    constructor() {
      FakeSearchAddon.instances.push(this);
    }
    findNext(text: string) {
      this.next.push(text);
    }
    findPrevious(text: string) {
      this.previous.push(text);
    }
    clearDecorations() {
      this.cleared += 1;
    }
    onDidChangeResults(listener: (results: { resultIndex: number; resultCount: number }) => void) {
      this.listener = listener;
      return { dispose: () => { this.listener = null; } };
    }
    fire(resultIndex: number, resultCount: number) {
      this.listener?.({ resultIndex, resultCount });
    }
  }

  const terminalsFn = vi.fn();
  const codeRootsFn = vi.fn();
  const forgetPersonKey = vi.fn();

  return { shell, terminalsFn, codeRootsFn, forgetPersonKey, FakeTerminal, FakeFitAddon, FakeSearchAddon };
});

vi.mock("../api", () => ({
  checkoutApi: (root: CodeRoot) => ({
    terminals: mocks.terminalsFn,
    openTerminal: vi.fn(),
    renameTerminal: vi.fn(),
    closeTerminal: vi.fn(),
    scrollback: vi.fn().mockResolvedValue({ text: "" }),
    socketUrl: (id: string, observe = false) =>
      `${root.projectId}/${id}${observe ? "?observe=true" : ""}`,
  }),
  codeRoots: mocks.codeRootsFn,
  forgetPersonKey: mocks.forgetPersonKey,
  personKeyProtocols: async () => ["orbyn.v1"],
}));

vi.mock("@xterm/xterm", () => ({ Terminal: mocks.FakeTerminal }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: mocks.FakeFitAddon }));
vi.mock("@xterm/addon-search", () => ({ SearchAddon: mocks.FakeSearchAddon }));

class FakeSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  static instances: FakeSocket[] = [];
  readyState = FakeSocket.CONNECTING;
  binaryType = "blob";
  sent: string[] = [];
  onopen: (() => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onmessage: ((event: { data: string | ArrayBuffer }) => void) | null = null;
  constructor() {
    FakeSocket.instances.push(this);
  }
  send(data: string | Uint8Array) {
    this.sent.push(typeof data === "string" ? data : new TextDecoder().decode(data));
  }
  close() {
    this.readyState = FakeSocket.CLOSED;
  }
  open() {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.();
  }
  emitMessage(data: string | ArrayBuffer) {
    this.onmessage?.({ data });
  }
  emitClose(code: number, reason = "") {
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.({ code, reason } as CloseEvent);
  }
}

class FakeResizeObserver {
  static instances: FakeResizeObserver[] = [];
  callback: ResizeObserverCallback;
  constructor(callback: ResizeObserverCallback) {
    this.callback = callback;
    FakeResizeObserver.instances.push(this);
  }
  observe() {}
  unobserve() {}
  disconnect() {}
  fire() {
    this.callback([], this);
  }
}

let frames: Map<number, FrameRequestCallback>;
let nextFrameId = 0;
let canceledFrames: number[] = [];

const flushFrames = () => {
  act(() => {
    const entries = [...frames.entries()];
    frames.clear();
    for (const [, cb] of entries) cb(0);
  });
};

const originalTypography = useUi.getState().typography;
const originalPlatform = Object.getOwnPropertyDescriptor(Navigator.prototype, "platform");

beforeEach(() => {
  window.sessionStorage.clear();
  mocks.FakeTerminal.instances.length = 0;
  mocks.FakeFitAddon.instances.length = 0;
  mocks.FakeSearchAddon.instances.length = 0;
  FakeSocket.instances.length = 0;
  FakeResizeObserver.instances.length = 0;
  frames = new Map();
  nextFrameId = 0;
  canceledFrames = [];

  mocks.terminalsFn.mockReset().mockResolvedValue([{ ...mocks.shell }]);
  mocks.codeRootsFn.mockReset().mockResolvedValue({ git: true, worktrees: [] });
  mocks.forgetPersonKey.mockReset();

  useUi.setState({ typography: { ...originalTypography, terminalSize: 13, codeFont: "" } });
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("ResizeObserver", FakeResizeObserver);
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    const id = ++nextFrameId;
    frames.set(id, cb);
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    if (frames.delete(id)) canceledFrames.push(id);
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  if (originalPlatform) Object.defineProperty(Navigator.prototype, "platform", originalPlatform);
  else Reflect.deleteProperty(navigator, "platform");
  Reflect.deleteProperty(document, "fonts");
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.removeAttribute("data-preset");
  document.documentElement.style.removeProperty("--color-background");
  document.documentElement.style.removeProperty("--color-text");
  document.documentElement.style.removeProperty("--ansi-green");
  useUi.setState({ typography: originalTypography });
});

describe("CodeTerminal theme, sizing, fonts, and full PTY UX", () => {
  it("reacts to theme/preset mutations and font changes without reconnecting, waits for fonts.ready, and throttles ResizeObserver", async () => {
    let resolveFonts!: () => void;
    const fontsReady = new Promise<void>((resolve) => { resolveFonts = resolve; });
    Object.defineProperty(document, "fonts", { configurable: true, value: { ready: fontsReady } });

    document.documentElement.style.setProperty("--color-background", "#ffffff");
    document.documentElement.style.setProperty("--color-text", "#141414");
    document.documentElement.style.setProperty("--ansi-green", "#166534");

    const root = { projectId: "theme-p", worktreeId: "main", revision: "r1" };
    const view = render(<CodeTerminal root={root} onClose={() => undefined} />);
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));

    const mount = document.querySelector<HTMLElement>(".code-pty-mount")!;
    expect(mount.parentElement).toHaveClass("code-pty-screen");
    Object.defineProperty(mount, "clientWidth", { configurable: true, value: 800 });
    Object.defineProperty(mount, "clientHeight", { configurable: true, value: 300 });

    const term = mocks.FakeTerminal.instances[0]!;
    const fit = mocks.FakeFitAddon.instances[0]!;
    expect(term.options.scrollback).toBe(5000);
    expect(term.options.theme).toMatchObject({
      background: "#ffffff",
      foreground: "#141414",
      green: "#166534",
    });

    act(() => FakeSocket.instances[0]!.open());
    expect(fit.fits).toBe(0);
    await act(async () => {
      resolveFonts();
      await fontsReady;
    });
    expect(fit.fits).toBe(1);
    expect(FakeSocket.instances[0]!.sent).toContain(JSON.stringify({ cols: 80, rows: 24 }));

    document.documentElement.style.setProperty("--color-background", "#161616");
    document.documentElement.setAttribute("data-theme", "dark");
    document.documentElement.setAttribute("data-preset", "dim");
    await waitFor(() => expect(term.options.theme).toMatchObject({ background: "#161616" }));
    expect(FakeSocket.instances).toHaveLength(1);

    act(() =>
      useUi.setState({
        typography: { ...originalTypography, terminalSize: 16, codeFont: '"Fira Code", monospace' },
      }),
    );
    expect(term.options.fontSize).toBe(16);
    expect(term.options.fontFamily).toBe('"Fira Code", monospace');
    expect(fit.fits).toBe(2);
    expect(FakeSocket.instances).toHaveLength(1);

    FakeResizeObserver.instances.at(-1)!.fire();
    FakeResizeObserver.instances.at(-1)!.fire();
    expect(fit.fits).toBe(2);
    flushFrames();
    expect(fit.fits).toBe(3);

    FakeResizeObserver.instances.at(-1)!.fire();
    view.unmount();
    expect(canceledFrames.length).toBeGreaterThan(0);
  });

  it("supports search, clear, copy/paste, file/URL links, and LocalhostPreviewPill", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    const readText = vi.fn().mockResolvedValue("echo hi");
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText, readText },
    });
    const openFile = vi.fn();
    const openWindow = vi.spyOn(window, "open").mockReturnValue(null);

    const root = { projectId: "ux-p", worktreeId: "main", revision: "r1" };
    render(
      <CodeTerminal
        root={root}
        cwd="/workspace/app"
        onOpenFileLink={openFile}
        onClose={() => undefined}
      />,
    );
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));
    act(() => FakeSocket.instances[0]!.open());

    const term = mocks.FakeTerminal.instances[0]!;
    const search = mocks.FakeSearchAddon.instances[0]!;

    fireEvent.click(screen.getByRole("button", { name: "Clear terminal" }));
    expect(term.cleared).toBe(1);
    const ctrlL = new KeyboardEvent("keydown", { key: "l", ctrlKey: true, cancelable: true });
    expect(term.keyHandler!(ctrlL)).toBe(true);
    expect(term.cleared).toBe(2);

    term.selection = "selected text";
    const copyEvent = new KeyboardEvent("keydown", { key: "C", ctrlKey: true, shiftKey: true, cancelable: true });
    expect(term.keyHandler!(copyEvent)).toBe(false);
    expect(writeText).toHaveBeenCalledWith("selected text");
    const sigint = new KeyboardEvent("keydown", { key: "c", ctrlKey: true, cancelable: true });
    expect(term.keyHandler!(sigint)).toBe(true);

    const pasteEvent = new KeyboardEvent("keydown", { key: "V", ctrlKey: true, shiftKey: true, cancelable: true });
    expect(term.keyHandler!(pasteEvent)).toBe(false);
    await waitFor(() => expect(term.pasted).toEqual(["echo hi"]));

    fireEvent.click(screen.getByRole("button", { name: "Search terminal" }));
    const searchInput = await screen.findByRole("textbox", { name: "Search the terminal" });
    fireEvent.change(searchInput, { target: { value: "needle" } });
    expect(search.next).toEqual(["needle"]);
    act(() => search.fire(0, 2));
    expect(screen.getByText("1 of 2")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Previous match" }));
    expect(search.previous).toEqual(["needle"]);
    fireEvent.keyDown(searchInput, { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "Search the terminal" })).toBeNull();

    term.lines = [{ text: "open src/main.ts:14:5 and https://example.com/docs", wrapped: false }];
    const links: { text: string; activate(): void }[] = [];
    term.linkProviders[0]!.provideLinks(1, (found) => {
      if (Array.isArray(found)) links.push(...(found as { text: string; activate(): void }[]));
    });
    expect(links.map((item) => item.text)).toEqual(["src/main.ts:14:5", "https://example.com/docs"]);
    links[0]!.activate();
    expect(openFile).toHaveBeenCalledWith("src/main.ts", 14, 5);
    links[1]!.activate();
    expect(openWindow).toHaveBeenCalledWith("https://example.com/docs", "_blank", "noopener,noreferrer");

    act(() => FakeSocket.instances[0]!.emitMessage("Local: http://localhost:5173/app\r\n"));
    const pill = await screen.findByRole("button", { name: "Open in browser: localhost:5173" });
    fireEvent.click(pill);
    expect(openWindow).toHaveBeenCalledWith("http://localhost:5173/app", "_blank", "noopener,noreferrer");
  });

  it("wires macOS Cmd+K clear, Cmd+C copy, Cmd+V paste, and Cmd+F search", async () => {
    Object.defineProperty(navigator, "platform", { configurable: true, value: "MacIntel" });
    const writeText = vi.fn().mockResolvedValue(undefined);
    const readText = vi.fn().mockResolvedValue("pbpaste");
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText, readText },
    });

    const root = { projectId: "mac-p", worktreeId: "main", revision: "r1" };
    render(<CodeTerminal root={root} onClose={() => undefined} />);
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));
    act(() => FakeSocket.instances[0]!.open());
    const term = mocks.FakeTerminal.instances[0]!;

    expect(term.keyHandler!(new KeyboardEvent("keydown", { key: "k", metaKey: true, cancelable: true }))).toBe(false);
    expect(term.cleared).toBe(1);

    term.selection = "mac copy";
    expect(term.keyHandler!(new KeyboardEvent("keydown", { key: "c", metaKey: true, cancelable: true }))).toBe(false);
    expect(writeText).toHaveBeenCalledWith("mac copy");

    expect(term.keyHandler!(new KeyboardEvent("keydown", { key: "v", metaKey: true, cancelable: true }))).toBe(false);
    await waitFor(() => expect(term.pasted).toEqual(["pbpaste"]));

    act(() => {
      expect(term.keyHandler!(new KeyboardEvent("keydown", { key: "f", metaKey: true, cancelable: true }))).toBe(false);
    });
    expect(await screen.findByRole("textbox", { name: "Search the terminal" })).toBeVisible();
  });

  it("blocks paste in read-only mode and hides maximize on narrow viewports in CSS", async () => {
    const readText = vi.fn().mockResolvedValue("blocked");
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText } });

    const root = { projectId: "ro-p", worktreeId: "main", revision: "r1" };
    render(<CodeTerminal root={root} readOnly onClose={() => undefined} />);
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));
    act(() => FakeSocket.instances[0]!.open());
    const term = mocks.FakeTerminal.instances[0]!;
    const pasteEvent = new KeyboardEvent("keydown", { key: "V", ctrlKey: true, shiftKey: true, cancelable: true });
    expect(term.keyHandler!(pasteEvent)).toBe(false);
    expect(readText).not.toHaveBeenCalled();
    expect(term.pasted).toEqual([]);

    const termCss = readFileSync(join(process.cwd(), "src/features/ide/terminal/CodeTerminal.css"), "utf8");
    const ideCss = readFileSync(join(process.cwd(), "src/features/ide/ideWorkspace.css"), "utf8");
    expect(termCss).toMatch(/@media \(max-width: 900px\)[\s\S]*\.code-pty-maximize\s*\{\s*display:\s*none;/);
    expect(ideCss).toContain(".code-grid[data-narrow] .code-pty-maximize { display: none; }");
    expect(ideCss).toContain(".code-grid:not([data-narrow]) .code-area:has(.code-pty[data-expanded]) > .code-terminal");
  });

  it("discriminates pre-upgrade 1006 between person auth rejection, checkout lock, and transient network drops", async () => {
    // 1. Pre-upgrade 1006 caused by stale person key -> calls forgetPersonKey once and shows Disconnected.
    mocks.terminalsFn
      .mockResolvedValueOnce([{ ...mocks.shell }])
      .mockRejectedValueOnce({ code: "person_required", status: 403 });
    const v1 = render(
      <CodeTerminal root={{ projectId: "p-auth", worktreeId: "wt1", revision: "r1" }} onClose={() => undefined} />,
    );
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));
    act(() => FakeSocket.instances[0]!.emitClose(1006, ""));
    await waitFor(() => expect(mocks.forgetPersonKey).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("button", { name: "Reconnect" })).toBeVisible();
    v1.unmount();

    // 2. Pre-upgrade 1006 caused by checkout lock -> shows read-only lock notice without forgetPersonKey.
    mocks.forgetPersonKey.mockReset();
    mocks.terminalsFn.mockResolvedValue([{ ...mocks.shell }]);
    mocks.codeRootsFn.mockResolvedValueOnce({
      git: true,
      worktrees: [{ id: "wt1", read_only: true, threads: [], checkout_revision: "r1" }],
    });
    const v2 = render(
      <CodeTerminal root={{ projectId: "p-lock", worktreeId: "wt1", revision: "r1" }} onClose={() => undefined} />,
    );
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(2));
    act(() => FakeSocket.instances[1]!.emitClose(1006, ""));
    expect(await screen.findByText("Checkout locked — terminal is read-only")).toBeVisible();
    expect(screen.getByRole("button", { name: "Watch read-only" })).toBeVisible();
    expect(mocks.forgetPersonKey).not.toHaveBeenCalled();
    v2.unmount();

    // 3. Pre-upgrade 1006 caused by transient network failure -> Disconnected without forgetPersonKey.
    mocks.terminalsFn
      .mockResolvedValueOnce([{ ...mocks.shell }])
      .mockRejectedValueOnce(new TypeError("Failed to fetch"));
    render(
      <CodeTerminal root={{ projectId: "p-drop", worktreeId: "wt1", revision: "r1" }} onClose={() => undefined} />,
    );
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(3));
    act(() => FakeSocket.instances[2]!.emitClose(1006, ""));
    expect(await screen.findByText("Disconnected")).toBeVisible();
    expect(mocks.forgetPersonKey).not.toHaveBeenCalled();
  });

  it("guards SearchAddon calls after terminal dispose", async () => {
    let captured: TerminalSearchControls | null = null;
    const fakeApi = {
      terminals: mocks.terminalsFn,
      openTerminal: vi.fn(),
      renameTerminal: vi.fn(),
      closeTerminal: vi.fn(),
      scrollback: vi.fn().mockResolvedValue({ text: "" }),
      socketUrl: () => "ws://localhost/t1",
    };
    const view = render(
      <CodeTerminalView
        api={fakeApi as never}
        session={{ ...mocks.shell }}
        observe={false}
        onExit={() => undefined}
        onRunAgain={() => undefined}
        onCloseTab={() => undefined}
        onOpenSearch={() => undefined}
        onLoopbackUrlsChange={() => undefined}
        onControlsReady={(controls) => { if (controls) captured = controls; }}
        handleRef={{ current: null }}
      />,
    );
    await waitFor(() => expect(captured).not.toBeNull());
    const search = mocks.FakeSearchAddon.instances[0]!;
    view.unmount();

    const listener = vi.fn();
    const unsub = captured!.onResults(listener);
    captured!.find("after-dispose", "next");
    captured!.find("", "next");
    unsub();

    expect(search.next).toEqual([]);
    expect(search.cleared).toBe(0);
    expect(search.listener).toBeNull();
  });
});
