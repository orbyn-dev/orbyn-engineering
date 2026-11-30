import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TerminalPanel } from "./TerminalPanel";
import { controlsOf, terminalKey } from "./terminalControls";

vi.mock("./input/TerminalInput", () => ({ TerminalInput: () => null }));
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    options: Record<string, unknown> = {};
    buffer = { active: { length: 0, baseY: 0, cursorY: 0, cursorX: 0, getLine: () => undefined } };
    parser = { registerOscHandler: () => ({ dispose() {} }) };
    attachCustomKeyEventHandler() {}
    loadAddon() {}
    open() {}
    onData() { return { dispose() {} }; }
    onSelectionChange() { return { dispose() {} }; }
    registerLinkProvider() { return { dispose() {} }; }
    clear() {}
    write() {}
    dispose() {}
  },
}));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));
vi.mock("@xterm/addon-search", () => ({
  SearchAddon: class {
    findNext() {}
    findPrevious() {}
    clearDecorations() {}
    onDidChangeResults() { return { dispose() {} }; }
  },
}));

let sockets: FakeSocket[] = [];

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

  constructor() {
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
}

beforeEach(() => {
  sockets = [];
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("__ORBYN_PREVIEWS__", true);
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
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
