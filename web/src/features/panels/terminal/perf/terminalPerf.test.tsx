import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import * as panelsApi from "../../api";
import { TerminalBar } from "../TerminalBar";
import { TerminalPanel } from "../TerminalPanel";
import { setAttentionApi } from "../attention/contract";
import { TerminalAttention } from "../attention/TerminalAttention";
import { useAttention } from "../attention/store";
import { CommandBlocks } from "../blocks/CommandBlocks";
import { setBlocksApi, type CommandBlock, type CommandBlocksApi } from "../blocks/blocksContract";
import { reportedCommandsOf } from "../shellOutcomes";
import { controlsOf, terminalKey } from "../terminalControls";

vi.mock("../input/TerminalInput", () => ({ TerminalInput: () => null }));

const fake = vi.hoisted(() => {
  type Marker = { line: number; isDisposed: boolean; dispose: ReturnType<typeof vi.fn> };
  class Terminal {
    static instances: Terminal[] = [];
    static markerLine = 0;
    cols = 80;
    rows = 24;
    options: Record<string, unknown>;
    lines: { text: string; wrapped: boolean }[] = [];
    markers: Marker[] = [];
    handlers = new Map<number, (data: string) => boolean>();
    disposed = false;
    cleared = 0;
    buffer = {
      active: {
        length: 0,
        baseY: 0,
        cursorY: 0,
        cursorX: 0,
        getLine: (row: number) =>
          this.lines[row]
            ? { isWrapped: this.lines[row]!.wrapped, translateToString: (_t?: boolean, from = 0) => this.lines[row]!.text.slice(from) }
            : undefined,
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
    attachCustomKeyEventHandler() {}
    loadAddon() {}
    open() {}
    onData() { return { dispose: () => undefined }; }
    onSelectionChange() { return { dispose: () => undefined }; }
    registerLinkProvider() { return { dispose: () => undefined }; }
    registerMarker() {
      const marker: Marker = {
        line: Terminal.markerLine,
        isDisposed: false,
        dispose: vi.fn(() => { marker.isDisposed = true; }),
      };
      this.markers.push(marker);
      return marker;
    }
    getSelection() { return ""; }
    getSelectionPosition() { return null; }
    clear() { this.cleared += 1; }
    write() {}
    dispose() { this.disposed = true; }
  }
  class FitAddon { fit() {} }
  class SearchAddon { clearDecorations() {} onDidChangeResults() { return { dispose: () => undefined }; } }
  return { Terminal, FitAddon, SearchAddon };
});

vi.mock("@xterm/xterm", () => ({ Terminal: fake.Terminal }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: fake.FitAddon }));
vi.mock("@xterm/addon-search", () => ({ SearchAddon: fake.SearchAddon }));

class FakeSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSED = 3;
  readyState = FakeSocket.CONNECTING;
  binaryType = "blob";
  onclose: (() => void) | null = null;
  close() { this.readyState = FakeSocket.CLOSED; }
  send() {}
}

function setHidden(hidden: boolean) {
  Object.defineProperty(document, "hidden", { value: hidden, configurable: true });
  act(() => {
    document.dispatchEvent(new Event("visibilitychange"));
  });
}

beforeEach(() => {
  fake.Terminal.instances.length = 0;
  fake.Terminal.markerLine = 0;
  Object.defineProperty(document, "hidden", { value: false, configurable: true });
  useAttention.getState().reset();
  useUi.setState({ theme: "dark", drafts: {}, toasts: [], terminalReveal: null });
  useConnection.setState({ offline: false, serviceDown: false });
});

afterEach(() => {
  cleanup();
  setAttentionApi(null);
  setBlocksApi(null);
  Object.defineProperty(document, "hidden", { value: false, configurable: true });
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("TerminalPanel marker disposal", () => {
  it("disposes ShellMarks markers on clear and unmount without double disposal", async () => {
    vi.stubGlobal("WebSocket", FakeSocket);
    vi.stubGlobal("__ORBYN_PREVIEWS__", true);
    vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
    vi.stubGlobal("requestAnimationFrame", () => 1);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);

    const { unmount } = render(<TerminalPanel threadId="th" terminalId="t2" />);
    const key = terminalKey("th", "t2");
    await waitFor(() => expect(controlsOf(key)).toBeDefined());
    const terminal = fake.Terminal.instances.at(-1)!;
    terminal.lines = [{ text: "npm test", wrapped: false }, { text: "ok", wrapped: false }];

    fake.Terminal.markerLine = 0;
    terminal.handlers.get(133)?.("B");
    fake.Terminal.markerLine = 1;
    terminal.handlers.get(133)?.("C");
    fake.Terminal.markerLine = 2;
    terminal.handlers.get(133)?.("D;0");

    const [m0, m1, m2] = terminal.markers;
    expect(m0!.dispose).toHaveBeenCalledTimes(1);
    expect(m1!.dispose).not.toHaveBeenCalled();
    expect(m2!.dispose).not.toHaveBeenCalled();
    expect(reportedCommandsOf(key)).toHaveLength(1);

    act(() => controlsOf(key)!.clear());
    expect(m1!.dispose).toHaveBeenCalledTimes(1);
    expect(m2!.dispose).toHaveBeenCalledTimes(1);
    expect(terminal.cleared).toBe(1);
    expect(reportedCommandsOf(key)).toEqual([]);

    fake.Terminal.markerLine = 0;
    terminal.handlers.get(133)?.("B");
    fake.Terminal.markerLine = 1;
    terminal.handlers.get(133)?.("C");
    const [m3, m4] = terminal.markers.slice(3);
    expect(m3!.dispose).toHaveBeenCalledTimes(1);
    expect(m4!.dispose).not.toHaveBeenCalled();

    unmount();
    expect(m4!.dispose).toHaveBeenCalledTimes(1);
    expect(m1!.dispose).toHaveBeenCalledTimes(1);
    expect(m2!.dispose).toHaveBeenCalledTimes(1);
    expect(terminal.disposed).toBe(true);
  });
});

describe("visibility-gated timers", () => {
  const T0 = Date.UTC(2026, 10, 22, 14, 0, 0);

  it("gates TerminalAttention useNow interval on visibility and refreshes immediately on return", () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(T0 + 10_000);
    setAttentionApi({ subscribe: () => () => undefined });
    act(() => {
      useAttention.getState().receive({
        seq: 1,
        ts: new Date(T0).toISOString(),
        thread_id: "t1",
        event: {
          type: "CUSTOM",
          name: "orbyn.terminal_attention",
          value: { v: 1, op: "waiting", id: "a1", terminal_id: "tm1", terminal_title: "dev", engine: "claude", kind: "yes_no", since: new Date(T0).toISOString(), excerpt: ["Continue?"] },
        },
      });
    });

    render(<TerminalAttention threadId="t1" onOpen={() => undefined} />);
    expect(screen.getByText(/It stopped printing 10 s ago/)).toBeInTheDocument();
    expect(vi.getTimerCount()).toBeGreaterThan(0);

    setHidden(true);
    expect(vi.getTimerCount()).toBe(0);
    act(() => { vi.advanceTimersByTime(25_000); });
    expect(screen.getByText(/It stopped printing 10 s ago/)).toBeInTheDocument();

    setHidden(false);
    expect(screen.getByText(/It stopped printing 35 s ago/)).toBeInTheDocument();
    expect(vi.getTimerCount()).toBeGreaterThan(0);
    act(() => { vi.advanceTimersByTime(10_000); });
    expect(screen.getByText(/It stopped printing 45 s ago/)).toBeInTheDocument();
  });

  it("pauses TerminalBar backoff timer while hidden and resumes immediately on return", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const listTerminals = vi.spyOn(panelsApi, "listTerminals").mockResolvedValue([]);

    const { unmount } = render(<TerminalBar threadId="th" onOpen={() => undefined} />);
    await act(async () => { await Promise.resolve(); });
    expect(listTerminals).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(1);

    setHidden(true);
    expect(vi.getTimerCount()).toBe(0);
    await act(async () => { await vi.advanceTimersByTimeAsync(120_000); });
    expect(listTerminals).toHaveBeenCalledTimes(1);

    setHidden(false);
    await act(async () => { await Promise.resolve(); });
    expect(listTerminals).toHaveBeenCalledTimes(2);
    expect(vi.getTimerCount()).toBe(1);

    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("pauses CommandBlocks polling and useNow while hidden and refreshes immediately on return", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(T0 + 42_000);
    const running: CommandBlock = {
      id: "r", command: "npm run dev", started_at: new Date(T0).toISOString(), ended_at: null, exit_code: null,
      cwd: "/work", output_bytes: 0, truncated: false, dropped_lines: 0, fullscreen: false,
    };
    const api: CommandBlocksApi = {
      list: vi.fn(async () => ({ blocks: [running], next_before: null, limits: { max_blocks: 500, max_block_bytes: 1_048_576, max_total_bytes: 8_388_608 } })),
      output: vi.fn(async () => ({ text: "", next: null, total_lines: null, dropped_lines: 0 })),
    };
    setBlocksApi(api);

    render(<CommandBlocks threadId="th" terminalId="main" />);
    await act(async () => { await vi.advanceTimersByTimeAsync(10); });
    expect(api.list).toHaveBeenCalledTimes(1);
    expect(screen.getByText("0:42")).toBeInTheDocument();
    expect(vi.getTimerCount()).toBeGreaterThan(0);

    setHidden(true);
    expect(vi.getTimerCount()).toBe(0);
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(api.list).toHaveBeenCalledTimes(1);
    expect(screen.getByText("0:42")).toBeInTheDocument();

    setHidden(false);
    await act(async () => { await Promise.resolve(); });
    expect(api.list).toHaveBeenCalledTimes(2);
    expect(screen.getByText("0:52")).toBeInTheDocument();
    expect(vi.getTimerCount()).toBeGreaterThan(0);
    await act(async () => { await vi.advanceTimersByTimeAsync(2_100); });
    expect(api.list).toHaveBeenCalledTimes(3);
  });
});
