import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../api";
import { useComposerChips } from "../../../product/state/composerChipStore";
import * as codeNavigation from "../../../product/state/navigation/codeNavigation";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Toasts } from "../../../product/ui/Toasts";
import { TerminalPanel } from "./TerminalPanel";
import { controlsOf, fitAllTerminals, terminalKey } from "./terminalControls";

vi.mock("./input/TerminalInput", () => ({ TerminalInput: () => <div>Terminal input</div> }));

const fake = vi.hoisted(() => {
  class Terminal {
    static instances: Terminal[] = [];
    static markerLine = 0;
    cols = 80;
    rows = 24;
    options: Record<string, unknown>;
    lines: { text: string; wrapped: boolean }[] = [];
    written: (string | Uint8Array)[] = [];
    cleared = 0;
    disposed = false;
    elements: HTMLElement[] = [];
    dataHandlers: ((data: string) => void)[] = [];
    selectionHandlers: (() => void)[] = [];
    linkProviders: { provideLinks(row: number, callback: (links: unknown) => void): void }[] = [];
    handlers = new Map<number, (data: string) => boolean>();
    selection = "";
    selectionPosition: { start: { y: number }; end: { y: number } } | null = null;
    keyHandler: ((event: KeyboardEvent) => boolean) | null = null;
    buffer = {
      active: {
        length: 0,
        baseY: 0,
        cursorY: 0,
        cursorX: 0,
        getLine: (row: number) => {
          const line = this.lines[row];
          return line
            ? {
                isWrapped: line.wrapped,
                line: row,
                getCell: (x: number) => ({ getWidth: () => 1, getChars: () => line.text.charAt(x) }),
                translateToString: (_trim?: boolean, from = 0) => line.text.slice(from),
              }
            : undefined;
        },
      },
    };
    parser = {
      registerOscHandler: (ident: number, handler: (data: string) => boolean) => {
        this.handlers.set(ident, handler);
        return { dispose: () => this.handlers.delete(ident) };
      },
    };

    constructor(options: Record<string, unknown>) {
      this.options = options;
      Terminal.instances.push(this);
    }
    attachCustomKeyEventHandler(handler: (event: KeyboardEvent) => boolean) {
      this.keyHandler = handler;
    }
    loadAddon() {}
    open(element: HTMLElement) {
      this.elements.push(element);
      const textarea = document.createElement("textarea");
      textarea.className = "xterm-helper-textarea";
      element.append(textarea);
    }
    onData(handler: (data: string) => void) {
      this.dataHandlers.push(handler);
      return { dispose: () => undefined };
    }
    onSelectionChange(handler: () => void) {
      this.selectionHandlers.push(handler);
      return { dispose: () => undefined };
    }
    registerLinkProvider(provider: { provideLinks(row: number, callback: (links: unknown) => void): void }) {
      this.linkProviders.push(provider);
      return { dispose: () => undefined };
    }
    registerMarker() {
      return { line: Terminal.markerLine, isDisposed: false };
    }
    getSelection() {
      return this.selection;
    }
    getSelectionPosition() {
      return this.selectionPosition;
    }
    clear() {
      this.cleared += 1;
    }
    write(data: string | Uint8Array) {
      this.written.push(data);
    }
    dispose() {
      this.disposed = true;
    }
  }

  class FitAddon {
    static instances: FitAddon[] = [];
    fits = 0;
    constructor() {
      FitAddon.instances.push(this);
    }
    fit() {
      this.fits += 1;
    }
  }

  class SearchAddon {
    static instances: SearchAddon[] = [];
    next: string[] = [];
    previous: string[] = [];
    cleared = 0;
    options: unknown[] = [];
    listener: ((results: { resultIndex: number; resultCount: number }) => void) | null = null;
    constructor() {
      SearchAddon.instances.push(this);
    }
    findNext(text: string, options: unknown) {
      this.next.push(text);
      this.options.push(options);
    }
    findPrevious(text: string, options: unknown) {
      this.previous.push(text);
      this.options.push(options);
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

  return { Terminal, FitAddon, SearchAddon };
});

vi.mock("@xterm/xterm", () => ({ Terminal: fake.Terminal }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: fake.FitAddon }));
vi.mock("@xterm/addon-search", () => ({ SearchAddon: fake.SearchAddon }));

let sockets: FakeSocket[] = [];
let observers: FakeResizeObserver[] = [];
let frames: FrameRequestCallback[] = [];

class FakeSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  readyState = FakeSocket.CONNECTING;
  binaryType = "blob";
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((message: { data: string | ArrayBuffer }) => void) | null = null;
  sent: string[] = [];
  url: string;
  protocols: string[] | undefined;

  constructor(url: string, protocols?: string[]) {
    this.url = url;
    this.protocols = protocols;
    sockets.push(this);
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

  message(data: string | ArrayBuffer) {
    this.onmessage?.({ data });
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

const terminalOf = () => fake.Terminal.instances.at(-1)!;
const searchOf = () => fake.SearchAddon.instances.at(-1)!;
const fitOf = () => fake.FitAddon.instances.at(-1)!;
const socketOf = (at = -1) => sockets.at(at)!;

async function show(props: { threadId?: string; terminalId?: string; observe?: boolean; autoFocus?: boolean } = {}) {
  const view = render(<TerminalPanel threadId="th" terminalId="t2" {...props} />);
  await waitFor(() => expect(sockets.length).toBeGreaterThan(0));
  await waitFor(() => expect(fake.Terminal.instances.length).toBeGreaterThan(0));
  await waitFor(() => expect(controlsOf(terminalKey(props.threadId ?? "th", props.terminalId ?? "t2"))).toBeDefined());
  return {
    terminal: terminalOf(),
    socket: socketOf(),
    controls: controlsOf(terminalKey(props.threadId ?? "th", props.terminalId ?? "t2"))!,
    unmount: view.unmount,
  };
}

const fireFrame = () => {
  act(() => {
    for (const callback of frames.splice(0)) callback(0);
  });
};

beforeEach(() => {
  sockets = [];
  observers = [];
  frames = [];
  fake.Terminal.instances.length = 0;
  fake.FitAddon.instances.length = 0;
  fake.SearchAddon.instances.length = 0;
  fake.Terminal.markerLine = 0;
  FakeResizeObserver.instances.length = 0;
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("__ORBYN_PREVIEWS__", true);
  vi.stubGlobal(
    "ResizeObserver",
    class extends FakeResizeObserver {
      constructor(callback: ResizeObserverCallback) {
        super(callback);
        observers.push(this);
      }
    },
  );
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    frames.push(callback);
    return frames.length;
  });
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  useUi.setState({ drafts: {}, theme: "dark", toasts: [] });
  useComposerChips.setState({ chips: {} });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.documentElement.style.removeProperty("--color-background");
  document.documentElement.style.removeProperty("--color-text");
  document.documentElement.style.removeProperty("--color-selected");
});

describe("a line held for a terminal socket", () => {
  it("sends it once on the next socket that opens after the first closes before opening", async () => {
    const user = userEvent.setup();
    render(<TerminalPanel threadId="th" terminalId="t2" />);
    await waitFor(() => expect(sockets).toHaveLength(1));
    await waitFor(() => expect(controlsOf(terminalKey("th", "t2"))).toBeDefined());
    const controls = controlsOf(terminalKey("th", "t2"))!;
    act(() => controls.writeWhenReady?.("npm test"));
    expect(sockets[0]?.sent).toEqual([]);

    act(() => {
      sockets[0]?.close();
      sockets[0]?.onclose?.();
    });
    await user.click(await screen.findByRole("button", { name: "Reconnect" }));
    await waitFor(() => expect(sockets).toHaveLength(2));
    expect(sockets[1]?.sent).toEqual([]);

    act(() => sockets[1]?.open());
    expect(sockets[1]?.sent).toEqual(["npm test"]);
    expect(sockets[0]?.sent).toEqual([]);
  });

  it("keeps it through a Watch socket and sends it once on the next writable one", async () => {
    const { rerender } = render(<TerminalPanel threadId="th" terminalId="t3" />);
    await waitFor(() => expect(sockets).toHaveLength(1));
    await waitFor(() => expect(controlsOf(terminalKey("th", "t3"))).toBeDefined());
    act(() => controlsOf(terminalKey("th", "t3"))!.writeWhenReady?.("npm test"));

    rerender(<TerminalPanel threadId="th" terminalId="t3" observe />);
    await waitFor(() => expect(sockets).toHaveLength(2));
    act(() => sockets[1]?.open());
    expect(sockets[1]?.sent).toEqual([]);

    rerender(<TerminalPanel threadId="th" terminalId="t3" />);
    await waitFor(() => expect(sockets).toHaveLength(3));
    act(() => sockets[2]?.open());
    expect(sockets[2]?.sent).toEqual(["npm test"]);
    expect(sockets[0]?.sent).toEqual([]);
    expect(sockets[1]?.sent).toEqual([]);
  });
});

describe("a terminal's connection", () => {
  it("shows Connecting, Connected and Disconnected, and reconnects on its button", async () => {
    render(<TerminalPanel threadId="th" terminalId="t2" />);
    expect(screen.getByRole("group", { name: "Terminal" })).toBeInTheDocument();
    expect(screen.getByText("Connecting")).toBeInTheDocument();
    await waitFor(() => expect(sockets).toHaveLength(1));
    act(() => socketOf().open());
    expect(screen.getByText("Connected")).toBeInTheDocument();
    expect(screen.getByText("Terminal input")).toBeInTheDocument();

    act(() => {
      socketOf().close();
      socketOf().onclose?.();
    });
    expect(screen.getByText("Disconnected")).toBeInTheDocument();
    expect(screen.queryByText("Terminal input")).toBeNull();

    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Reconnect" }));
    await waitFor(() => expect(sockets).toHaveLength(2));
    expect(screen.getByText("Connecting")).toBeInTheDocument();
    act(() => socketOf().open());
    expect(screen.getByText("Connected")).toBeInTheDocument();
  });

  it("writes what the socket receives and reads the scrollback back", async () => {
    const { terminal, socket, controls } = await show();
    act(() => socket.open());
    act(() => {
      socket.message("hello");
      socket.message(new TextEncoder().encode("array").buffer);
    });
    expect(socket.url).toContain("browser=true");
    const control = JSON.stringify({ type: "browser.open", threadId: "th", terminalId: "t2", url: "https://example.org/" });
    act(() => socket.message(new TextEncoder().encode(control).buffer));
    expect(new TextDecoder().decode(terminal.written[2] as Uint8Array)).toBe(control);
    act(() => socket.message(control));
    expect(terminal.written).toHaveLength(3);
    expect(terminal.written[0]).toBe("hello");
    expect(terminal.written[1]).toBeInstanceOf(Uint8Array);
    expect(new TextDecoder().decode(terminal.written[1] as Uint8Array)).toBe("array");
    act(() => terminal.dataHandlers.forEach((handler) => handler("typed")));
    expect(socket.sent).toContain("typed");

    terminal.lines = [
      { text: "one ", wrapped: false },
      { text: "two", wrapped: true },
      { text: "three", wrapped: false },
    ];
    terminal.buffer.active.length = 3;
    expect(controls.output()).toBe("one two\nthree");
  });

  it("sends a resize only when the socket is open and the size changed", async () => {
    const { terminal, socket, controls } = await show();
    act(() => socket.open());
    expect(controls).toBeDefined();
    const host = document.querySelector<HTMLElement>(".terminal-host")!;
    Object.defineProperty(host, "clientWidth", { configurable: true, value: 800 });
    Object.defineProperty(host, "clientHeight", { configurable: true, value: 400 });
    observers.at(-1)!.fire();
    fireFrame();
    expect(fitOf().fits).toBe(1);
    expect(socket.sent[0]).toBe(JSON.stringify({ cols: 80, rows: 24 }));

    observers.at(-1)!.fire();
    fireFrame();
    expect(fitOf().fits).toBe(2);
    expect(socket.sent.filter((entry) => entry.startsWith("{"))).toHaveLength(1);

    terminal.cols = 100;
    observers.at(-1)!.fire();
    fireFrame();
    expect(socket.sent.at(-1)).toBe(JSON.stringify({ cols: 100, rows: 24 }));
  });

  it("repaints the terminal with the selected theme", async () => {
    document.documentElement.style.setProperty("--color-background", "#101010");
    document.documentElement.style.setProperty("--color-text", "#eeeeee");
    const { terminal } = await show();
    expect(terminal.options.theme).toMatchObject({ background: "#101010", foreground: "#eeeeee" });
    document.documentElement.style.setProperty("--color-background", "#202020");
    act(() => useUi.getState().setTheme("light"));
    expect(terminal.options.theme).toMatchObject({ background: "#202020" });
  });

  it("falls back to #ffffff and resolves opaque hex selectionBackground from --color-selected on open and first frame", async () => {
    const { terminal } = await show();
    expect(terminal.options.theme).toMatchObject({
      background: "#ffffff",
      selectionBackground: "#808080",
    });

    document.documentElement.style.setProperty("--color-background", "#ffffff");
    document.documentElement.style.setProperty("--color-selected", "rgba(0, 0, 0, 0.2)");
    fireFrame();
    expect(terminal.options.theme).toMatchObject({
      background: "#ffffff",
      selectionBackground: "#cccccc",
    });
  });

  it("focuses the terminal's input when it opens on request", async () => {
    await show({ autoFocus: true });
    expect(document.activeElement).toHaveClass("xterm-helper-textarea");
  });

  it("clears its controls and socket when it goes away", async () => {
    const { terminal, socket, controls, unmount } = await show();
    act(() => socket.open());
    expect(controlsOf(terminalKey("th", "t2"))).toBe(controls);
    unmount();
    expect(controlsOf(terminalKey("th", "t2"))).toBeUndefined();
    expect(terminal.disposed).toBe(true);
    expect(socket.readyState).toBe(FakeSocket.CLOSED);
  });
});

describe("what the terminal controls do", () => {
  it("searches, clears, types, interrupts and reports the current match", async () => {
    const { terminal, socket, controls } = await show();
    act(() => socket.open());
    const results: { index: number; count: number }[] = [];

    controls.find("", "next");
    expect(searchOf().cleared).toBe(1);
    controls.find("needle", "next");
    controls.find("needle", "previous");
    expect(searchOf().next).toEqual(["needle"]);
    expect(searchOf().previous).toEqual(["needle"]);
    expect(searchOf().options[0]).toMatchObject({ decorations: expect.any(Object) });

    const stop = controls.onResults((next) => results.push(next));
    act(() => searchOf().fire(1, 3));
    expect(results).toEqual([{ index: 1, count: 3 }]);
    stop();
    act(() => searchOf().fire(0, 0));
    expect(results).toEqual([{ index: 1, count: 3 }]);

    controls.clear();
    expect(terminal.cleared).toBe(1);
    controls.write("typed");
    expect(socket.sent).toContain("typed");
    controls.writeWhenReady?.("ready");
    expect(socket.sent).toContain("ready");
    controls.interrupt();
    expect(socket.sent).toContain("\u0003");
  });

  it("writes nothing after a close, holding a ready line until the next socket", async () => {
    const { socket, controls } = await show();
    controls.write("lost");
    controls.interrupt();
    controls.writeWhenReady?.("later");
    expect(socket.sent).toEqual([]);
    act(() => {
      socket.close();
      socket.onclose?.();
    });
    controls.write("still lost");
    expect(socket.sent).toEqual([]);

    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Reconnect" }));
    await waitFor(() => expect(sockets).toHaveLength(2));
    act(() => socketOf().open());
    expect(socketOf().sent).toEqual(["later"]);
  });

  it("watches without typing, interrupting or offering a selection", async () => {
    const { socket, controls } = await show({ observe: true });
    act(() => socket.open());
    expect(socket.url).toContain("observe=true");
    expect(socket.url).not.toContain("browser=true");
    expect(screen.queryByRole("button", { name: "Add selection" })).toBeNull();
    expect(screen.queryByText("Terminal input")).toBeNull();
    controls.write("ignored");
    controls.writeWhenReady?.("ignored");
    controls.interrupt();
    expect(socket.sent).toEqual([]);
  });

  it("opens an in-app address and routes a workspace file:line:col link to Code, and says when it cannot open", async () => {
    useWorkspace.setState({ threads: { th: { id: "th", project_id: "p1", cwd: "/repo" } as never } });
    const openCode = vi.spyOn(codeNavigation, "openCodeLocation").mockResolvedValue(undefined);
    const { terminal, socket } = await show();
    act(() => socket.open());
    terminal.lines = [{ text: "see https://example.com/a and src/main.ts:12:4", wrapped: false }];
    const links: { text: string; activate(): void }[] = [];
    terminal.linkProviders[0]!.provideLinks(1, (found) => {
      if (Array.isArray(found)) links.push(...(found as { text: string; activate(): void }[]));
    });
    expect(links.map((link) => link.text)).toEqual(["https://example.com/a", "src/main.ts:12:4"]);

    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    links[0]!.activate();
    expect(opened).toHaveBeenCalledWith("https://example.com/a", "_blank", "noopener,noreferrer");

    act(() => useUi.setState({ linkTarget: "in-app" }));
    links[0]!.activate();
    expect(useUi.getState().previewRequest).toBe("https://example.com/a");
    expect(useUi.getState().panelTab).toBe("browser");

    const preview = vi.spyOn(api, "openPreviewFile").mockResolvedValue({} as never);
    const resolve = vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "src/main.ts", repository_path: "src/main.ts" });
    await act(async () => links[1]!.activate());
    expect(preview).not.toHaveBeenCalled();
    expect(openCode).toHaveBeenCalledWith(expect.objectContaining({ project_id: "p1", path: "src/main.ts", line: 12, column: 4, worktreePath: "/repo", switch_to_ide: true }));

    render(<Toasts />);
    resolve.mockResolvedValueOnce({ cwd: "/repo", checkout_path: null, repository_path: null });
    await act(async () => links[1]!.activate());
    expect(await screen.findByText("File unavailable in this checkout.")).toBeVisible();
    expect(openCode).toHaveBeenCalledTimes(1);
    expect(preview).not.toHaveBeenCalled();

    resolve.mockRejectedValue(new ApiFailure("not_found", "The file is gone.", 404));
    await act(async () => links[1]!.activate());
    expect(await screen.findByText("Couldn't open it. The file is gone.")).toBeVisible();
  });

  it("adds a marked command selection to the message, and refuses one over the limit", async () => {
    const { terminal, socket } = await show();
    act(() => socket.open());
    const user = userEvent.setup();
    terminal.lines = [
      { text: "npm test", wrapped: false },
      { text: "all green", wrapped: false },
    ];
    terminal.buffer.active.length = 2;
    fake.Terminal.markerLine = 0;
    expect(terminal.handlers.get(133)?.("B")).toBe(true);
    fake.Terminal.markerLine = 2;
    expect(terminal.handlers.get(133)?.("C")).toBe(true);
    terminal.selection = "all green\n";
    terminal.selectionPosition = { start: { y: 2 }, end: { y: 3 } };
    act(() => terminal.selectionHandlers.forEach((handler) => handler()));
    const add = screen.getByRole("button", { name: "Add selection" });
    expect(add).toBeEnabled();
    await user.click(add);
    const chips = useComposerChips.getState().chips.th ?? [];
    expect(chips).toHaveLength(1);
    expect(chips[0]).toMatchObject({
      kind: "terminal",
      output: "all green",
      lineStart: 3,
      lineEnd: 4,
      command: "npm test\nall green",
      exitCode: null,
    });
    render(<Toasts />);
    expect(screen.getByText("Selection added to your message")).toBeVisible();

    act(() => useUi.setState({ drafts: { th: "x".repeat(120_001) } }));
    await user.click(screen.getByRole("button", { name: "Add selection" }));
    expect(await screen.findByText("Terminal selection exceeds the message limit. Select a smaller excerpt.")).toBeVisible();
    expect(useComposerChips.getState().chips.th).toHaveLength(1);

    terminal.selection = "   ";
    act(() => terminal.selectionHandlers.forEach((handler) => handler()));
    expect(screen.getByRole("button", { name: "Add selection" })).toBeDisabled();
  });

  it("portals status controls into statusSlot without .panel-bar and supports fitAllTerminals()", async () => {
    const slot = document.createElement("span");
    document.body.append(slot);
    render(<TerminalPanel threadId="th" terminalId="t9" statusSlot={slot} />);
    await waitFor(() => expect(sockets).toHaveLength(1));
    await waitFor(() => expect(controlsOf(terminalKey("th", "t9"))).toBeDefined());
    expect(document.querySelector(".terminal-panel .panel-bar")).toBeNull();
    expect(slot.querySelector(".term-conn-pill")).toHaveTextContent("Connecting");
    act(() => socketOf().open());
    expect(slot.querySelector(".term-conn-pill")).toHaveAttribute("data-state", "open");
    expect(slot.querySelector(".term-conn-pill")).toHaveTextContent("Connected");
    const host = document.querySelector<HTMLElement>(".terminal-host")!;
    Object.defineProperty(host, "clientWidth", { configurable: true, value: 640 });
    Object.defineProperty(host, "clientHeight", { configurable: true, value: 240 });
    terminalOf().cols = 92;
    act(() => fitAllTerminals());
    expect(fitOf().fits).toBeGreaterThanOrEqual(1);
    expect(socketOf().sent.at(-1)).toBe(JSON.stringify({ cols: 92, rows: 24 }));
    slot.remove();
  });
});
