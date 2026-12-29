import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TerminalInfo } from "../../../generated/TerminalInfo";
import { useUi } from "../../../product/state/ui";
import type { CodeRoot } from "../api";
import { CodeTerminal } from "./CodeTerminal";

const mocks = vi.hoisted(() => {
  const makeInfo = (id: string, overrides: Partial<TerminalInfo> = {}): TerminalInfo => ({
    id,
    thread_id: "checkout",
    title: id,
    group: id,
    direction: null,
    alive: true,
    exit_code: null,
    clients: 1,
    script: null,
    created_at: "2026-01-01T00:00:00Z",
    cwd: "/workspace/app",
    ...overrides,
  });

  const shells: TerminalInfo[] = [];
  const connections: string[] = [];
  const forgetPersonKey = vi.fn();
  const openTerminal = vi.fn();
  const renameTerminal = vi.fn();
  const closeTerminal = vi.fn();
  const scrollback = vi.fn();
  let nextId = 1;

  class FakeTerminal {
    static instances: FakeTerminal[] = [];
    cols = 80;
    rows = 24;
    options: Record<string, unknown>;
    written: (string | Uint8Array)[] = [];
    disposed = false;
    constructor(options: Record<string, unknown>) {
      this.options = options;
      FakeTerminal.instances.push(this);
    }
    attachCustomKeyEventHandler() {}
    loadAddon() {}
    open() {}
    onData() {
      return { dispose: () => undefined };
    }
    registerLinkProvider() {
      return { dispose: () => undefined };
    }
    clear() {}
    focus() {}
    write(data: string | Uint8Array) {
      this.written.push(data);
    }
    dispose() {
      this.disposed = true;
    }
  }

  class FakeFitAddon {
    fit() {}
  }

  class FakeSearchAddon {
    findNext() {}
    findPrevious() {}
    clearDecorations() {}
    onDidChangeResults() {
      return { dispose: () => undefined };
    }
  }

  return {
    makeInfo,
    shells,
    connections,
    forgetPersonKey,
    openTerminal,
    renameTerminal,
    closeTerminal,
    scrollback,
    nextId: () => `term-${++nextId}`,
    resetNextId: () => { nextId = 1; },
    FakeTerminal,
    FakeFitAddon,
    FakeSearchAddon,
  };
});

vi.mock("../api", () => ({
  checkoutApi: (root: CodeRoot) => ({
    terminals: async () => mocks.shells.map((item) => ({ ...item })),
    openTerminal: mocks.openTerminal,
    renameTerminal: mocks.renameTerminal,
    closeTerminal: mocks.closeTerminal,
    scrollback: mocks.scrollback,
    socketUrl: (id: string, observe = false) =>
      `${root.projectId}/${id}${observe ? "?observe=true" : ""}`,
  }),
  codeRoots: vi.fn().mockResolvedValue({ git: true, worktrees: [] }),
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
  url: string;
  onopen: (() => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onmessage: ((event: { data: string | ArrayBuffer }) => void) | null = null;
  constructor(url: string) {
    this.url = url;
    mocks.connections.push(url);
    FakeSocket.instances.push(this);
  }
  send() {}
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

const originalTypography = useUi.getState().typography;

beforeEach(() => {
  window.sessionStorage.clear();
  mocks.connections.length = 0;
  mocks.resetNextId();
  mocks.shells.splice(0, mocks.shells.length, mocks.makeInfo("one"), mocks.makeInfo("two"));
  mocks.FakeTerminal.instances.length = 0;
  FakeSocket.instances.length = 0;

  mocks.forgetPersonKey.mockReset();
  mocks.openTerminal.mockReset().mockImplementation(async () => {
    const created = mocks.makeInfo(mocks.nextId());
    mocks.shells.push(created);
    return created;
  });
  mocks.renameTerminal.mockReset().mockImplementation(async (id: string, body: { title: string }) => {
    const found = mocks.shells.find((item) => item.id === id);
    const updated = { ...(found ?? mocks.makeInfo(id)), title: body.title };
    const at = mocks.shells.findIndex((item) => item.id === id);
    if (at >= 0) mocks.shells[at] = updated;
    return updated;
  });
  mocks.closeTerminal.mockReset().mockImplementation(async (id: string) => {
    const at = mocks.shells.findIndex((item) => item.id === id);
    if (at >= 0) mocks.shells.splice(at, 1);
  });
  mocks.scrollback.mockReset().mockResolvedValue({ text: "saved output\r\n" });

  useUi.setState({ typography: { ...originalTypography, terminalSize: 13, codeFont: "" } });
  vi.stubGlobal("WebSocket", FakeSocket);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useUi.setState({ typography: originalTypography });
});

const renderTerm = (root: CodeRoot, extra: Partial<Parameters<typeof CodeTerminal>[0]> = {}) => (
  <CodeTerminal root={root} onClose={() => undefined} {...extra} />
);

describe("CodeTerminal checkout persistence and tabbed bar", () => {
  it("reconnects only the selected tab when returning to a Code checkout", async () => {
    const a = { projectId: "a", worktreeId: "main", revision: "rev" };
    const view = render(renderTerm(a));
    await waitFor(() => expect(mocks.connections).toEqual(["a/one"]));

    fireEvent.click(screen.getByRole("tab", { name: "two" }));
    await waitFor(() => expect(mocks.connections.at(-1)).toBe("a/two"));
    expect(screen.getByRole("tab", { name: "two" })).toHaveAttribute("aria-selected", "true");

    view.rerender(renderTerm({ ...a, projectId: "b" }));
    await waitFor(() => expect(mocks.connections.at(-1)).toBe("b/one"));
    expect(screen.getByRole("tab", { name: "one" })).toHaveAttribute("aria-selected", "true");

    view.rerender(renderTerm(a));
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "two" })).toHaveAttribute("aria-selected", "true"),
    );
    await waitFor(() => expect(mocks.connections).toEqual(["a/one", "a/two", "b/one", "a/two"]));
  });

  it("isolates a replacement checkout and forgets a missing shell after falling back", async () => {
    const root = { projectId: "project", worktreeId: "main", revision: "first" };
    const view = render(renderTerm(root));
    fireEvent.click(await screen.findByRole("tab", { name: "two" }));
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "two" })).toHaveAttribute("aria-selected", "true"),
    );

    view.rerender(renderTerm({ ...root, revision: "replacement" }));
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "one" })).toHaveAttribute("aria-selected", "true"),
    );

    mocks.shells.splice(0, mocks.shells.length, mocks.makeInfo("three"));
    view.rerender(renderTerm(root));
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "three" })).toHaveAttribute("aria-selected", "true"),
    );

    view.unmount();
    mocks.shells.unshift(mocks.makeInfo("two"));
    render(renderTerm(root));
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "three" })).toHaveAttribute("aria-selected", "true"),
    );
  });

  it("supports inline rename via double-click / button with Enter, Escape, and blur, plus cwd label and fitted open", async () => {
    const root = { projectId: "rename-p", worktreeId: "main", revision: "r1" };
    render(renderTerm(root, { cwd: "/Users/dev/orbyn-app" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "one" })).toBeVisible());
    expect(screen.getByText("workspace/app")).toBeVisible();

    // Double-click enters inline rename; Escape cancels without calling renameTerminal.
    fireEvent.doubleClick(screen.getByRole("tab", { name: "one" }));
    const escapeInput = screen.getByRole("textbox", { name: "Terminal name" });
    fireEvent.change(escapeInput, { target: { value: "ignored" } });
    fireEvent.keyDown(escapeInput, { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "Terminal name" })).toBeNull();
    expect(mocks.renameTerminal).not.toHaveBeenCalled();

    // Rename button + Enter followed synchronously by blur submits only once.
    fireEvent.click(screen.getByRole("button", { name: "Rename terminal" }));
    const enterInput = screen.getByRole("textbox", { name: "Terminal name" });
    fireEvent.change(enterInput, { target: { value: "build" } });
    fireEvent.submit(enterInput.closest("form")!);
    fireEvent.blur(enterInput);
    await waitFor(() => expect(mocks.renameTerminal).toHaveBeenCalledTimes(1));
    expect(mocks.renameTerminal).toHaveBeenCalledWith("one", { title: "build" });
    expect(await screen.findByRole("tab", { name: "build" })).toBeVisible();

    // Double-click + blur commits.
    fireEvent.doubleClick(screen.getByRole("tab", { name: "build" }));
    const blurInput = screen.getByRole("textbox", { name: "Terminal name" });
    fireEvent.change(blurInput, { target: { value: "server" } });
    fireEvent.blur(blurInput);
    await waitFor(() => expect(mocks.renameTerminal).toHaveBeenCalledWith("one", { title: "server" }));

    // Rapid double-click on New terminal fires openTerminal only once and sends fitted cols/rows.
    const body = document.querySelector<HTMLElement>(".code-pty-body")!;
    Object.defineProperty(body, "clientWidth", { configurable: true, value: 800 });
    Object.defineProperty(body, "clientHeight", { configurable: true, value: 300 });
    const addBtn = screen.getByRole("button", { name: "New terminal" });
    fireEvent.click(addBtn);
    fireEvent.click(addBtn);
    await waitFor(() => expect(mocks.openTerminal).toHaveBeenCalledTimes(1));
    expect(mocks.openTerminal).toHaveBeenCalledWith({
      cols: expect.any(Number),
      rows: expect.any(Number),
    });
    const openArg = mocks.openTerminal.mock.calls[0]![0] as { cols: number; rows: number };
    expect(openArg.cols).toBeGreaterThanOrEqual(20);
    expect(openArg.rows).toBeGreaterThanOrEqual(5);
  });

  it("falls back to cwd prop when terminal info has no cwd and restores focus on Delete close", async () => {
    mocks.shells.splice(
      0,
      mocks.shells.length,
      mocks.makeInfo("one", { cwd: undefined }),
      mocks.makeInfo("two", { cwd: undefined }),
    );
    const root = { projectId: "cwd-p", worktreeId: "main", revision: "r1" };
    render(renderTerm(root, { cwd: "/Users/dev/orbyn-app" }));
    expect(await screen.findByText("dev/orbyn-app")).toBeVisible();

    const firstTab = screen.getByRole("tab", { name: "one" });
    firstTab.focus();
    fireEvent.keyDown(firstTab, { key: "Delete" });
    await waitFor(() => expect(mocks.closeTerminal).toHaveBeenCalledWith("one"));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("tab", { name: "two" })));

    const lastTab = screen.getByRole("tab", { name: "two" });
    fireEvent.keyDown(lastTab, { key: "Delete" });
    await waitFor(() => expect(mocks.closeTerminal).toHaveBeenCalledWith("two"));
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "New terminal" })),
    );
  });
});

describe("CodeTerminal close semantics", () => {
  it("shows Exited (code) with Run again and Close on clean exit, clears localhost pills, and never calls forgetPersonKey", async () => {
    const root = { projectId: "exit-p", worktreeId: "main", revision: "r1" };
    render(renderTerm(root));
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));
    act(() => FakeSocket.instances[0]!.open());
    act(() => FakeSocket.instances[0]!.emitMessage("http://localhost:5173\r\n"));
    expect(await screen.findByRole("button", { name: "Open in browser: localhost:5173" })).toBeVisible();

    act(() => FakeSocket.instances[0]!.emitClose(1000, "exited:0"));

    expect(await screen.findByRole("status")).toHaveTextContent("Exited (0)");
    expect(screen.queryByRole("button", { name: "Open in browser: localhost:5173" })).toBeNull();
    expect(screen.queryByText(/Disconnected/i)).toBeNull();
    expect(screen.queryByRole("button", { name: "Reconnect" })).toBeNull();
    expect(mocks.forgetPersonKey).not.toHaveBeenCalled();
    expect(screen.getByRole("tab", { name: "one · Exited (0)" })).toHaveTextContent("Exited");
    expect(mocks.FakeTerminal.instances[0]!.options.disableStdin).toBe(true);

    // Run again spawns a fresh fitted terminal and selects it.
    fireEvent.click(screen.getByRole("button", { name: "Run again" }));
    await waitFor(() => expect(mocks.openTerminal).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(2));

    // Selecting the exited tab loads scrollback and allows Close.
    fireEvent.click(screen.getByRole("tab", { name: "one · Exited (0)" }));
    expect(await screen.findByRole("status")).toHaveTextContent("Exited (0)");
    await waitFor(() => expect(mocks.scrollback).toHaveBeenCalledWith("one"));
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(mocks.closeTerminal).toHaveBeenCalledWith("one"));
  });

  it("shows read-only lock notice on 4003, keeps Read only + Retry writable visible while observing, and recovers writable", async () => {
    const root = { projectId: "lock-p", worktreeId: "main", revision: "r1" };
    render(renderTerm(root));
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));
    act(() => FakeSocket.instances[0]!.open());
    act(() => FakeSocket.instances[0]!.emitClose(4003, "checkout_locked"));

    expect(await screen.findByText("Checkout locked — terminal is read-only")).toBeVisible();
    expect(mocks.forgetPersonKey).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Reconnect" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Watch read-only" }));
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(2));
    expect(FakeSocket.instances[1]!.url).toContain("observe=true");
    act(() => FakeSocket.instances[1]!.open());

    expect(screen.getByText("Read only")).toBeVisible();
    expect(screen.getByRole("status")).toHaveTextContent("Observing read-only — checkout was locked");
    fireEvent.click(screen.getByRole("button", { name: "Retry writable" }));

    await waitFor(() => expect(FakeSocket.instances).toHaveLength(3));
    expect(FakeSocket.instances[2]!.url).not.toContain("observe=true");
    act(() => FakeSocket.instances[2]!.open());
    expect(screen.queryByText("Read only")).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry writable" })).toBeNull();
  });

  it("forgets person key only on genuine 4001 auth rejection, not on generic transport drops", async () => {
    const root = { projectId: "auth-p", worktreeId: "main", revision: "r1" };
    render(renderTerm(root));
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));
    act(() => FakeSocket.instances[0]!.open());
    act(() => FakeSocket.instances[0]!.emitClose(1006, ""));

    expect(await screen.findByText("Disconnected")).toBeVisible();
    expect(mocks.forgetPersonKey).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(2));
    act(() => FakeSocket.instances[1]!.emitClose(4001, "person_required"));
    expect(mocks.forgetPersonKey).toHaveBeenCalledTimes(1);
    expect(await screen.findByText("Disconnected")).toBeVisible();
  });

  it("restores focus on terminal rename Enter/Escape (not external blur) and on exited banner Close", async () => {
    const external = document.createElement("button");
    external.textContent = "External";
    document.body.append(external);
    try {
      const root = { projectId: "focus-p", worktreeId: "main", revision: "r1" };
      render(renderTerm(root));
      await waitFor(() => expect(FakeSocket.instances).toHaveLength(1));

      // Escape cancels inline rename and returns focus to the tab button.
      const tabOne = screen.getByRole("tab", { name: "one" });
      fireEvent.doubleClick(tabOne);
      const escInput = screen.getByLabelText("Terminal name");
      expect(escInput).toHaveFocus();
      fireEvent.keyDown(escInput, { key: "Escape" });
      await waitFor(() => expect(screen.getByRole("tab", { name: "one" })).toHaveFocus());

      // Enter commits inline rename and returns focus to the renamed tab button.
      fireEvent.doubleClick(screen.getByRole("tab", { name: "one" }));
      const enterInput = screen.getByLabelText("Terminal name");
      fireEvent.change(enterInput, { target: { value: "api" } });
      fireEvent.submit(enterInput.closest("form")!);
      await waitFor(() => expect(mocks.renameTerminal).toHaveBeenCalledWith("one", { title: "api" }));
      await waitFor(() => expect(screen.getByRole("tab", { name: "api" })).toHaveFocus());

      // External blur commits without stealing focus from the external control.
      fireEvent.doubleClick(screen.getByRole("tab", { name: "api" }));
      const blurInput = screen.getByLabelText("Terminal name");
      external.focus();
      fireEvent.blur(blurInput);
      await waitFor(() => expect(screen.queryByLabelText("Terminal name")).toBeNull());
      expect(external).toHaveFocus();

      // Exited banner Close moves focus to remaining tab, then to New terminal when closing the last tab.
      act(() => FakeSocket.instances[0]!.open());
      act(() => FakeSocket.instances[0]!.emitClose(1000, "exited:0"));
      const closeBtn1 = await screen.findByRole("button", { name: "Close" });
      closeBtn1.focus();
      fireEvent.click(closeBtn1);
      await waitFor(() => expect(mocks.closeTerminal).toHaveBeenCalledWith("one"));
      await waitFor(() => expect(screen.getByRole("tab", { name: "two" })).toHaveFocus());

      await waitFor(() => expect(FakeSocket.instances).toHaveLength(2));
      act(() => FakeSocket.instances[1]!.open());
      act(() => FakeSocket.instances[1]!.emitClose(1000, "exited:0"));
      const closeBtn2 = await screen.findByRole("button", { name: "Close" });
      closeBtn2.focus();
      fireEvent.click(closeBtn2);
      await waitFor(() => expect(mocks.closeTerminal).toHaveBeenCalledWith("two"));
      await waitFor(() => expect(screen.getByRole("button", { name: "New terminal" })).toHaveFocus());
    } finally {
      external.remove();
    }
  });
});
