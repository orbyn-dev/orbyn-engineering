import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { sessionFor } from "../session/codeSession";
import { Workbench } from "../Workbench";
import { TERMINAL_HEIGHT_KEY } from "./TerminalResizer";

const state = vi.hoisted(() => ({
  layout: "small" as "small" | "wide",
  terminals: [
    {
      id: "t1",
      thread_id: "checkout",
      title: "zsh",
      group: "t1",
      direction: null,
      alive: true,
      exit_code: null,
      clients: 1,
      script: null,
      created_at: "2026-01-01T00:00:00Z",
      cwd: "/app",
    },
  ],
}));

vi.mock("../../../lib/useLayout", () => ({
  useLayoutWidth: () => state.layout,
}));

vi.mock("../api", () => ({
  checkoutApi: () => ({
    tree: async () => ({ entries: [] }),
    read: async () => ({ path: "a.ts", content: "", revision: "1", read_only: false, size: 0, max_bytes: 1024, binary: false, truncated: false }),
    save: async () => undefined,
    search: async () => ({ matches: [] }),
    diff: async () => [],
    stage: async () => undefined,
    fileAction: async () => undefined,
    terminals: async () => state.terminals.map((t) => ({ ...t })),
    openTerminal: async () => state.terminals[0]!,
    renameTerminal: async (_id: string, body: { title: string }) => ({ ...state.terminals[0]!, title: body.title }),
    closeTerminal: async () => undefined,
    scrollback: async () => ({ text: "" }),
    socketUrl: () => "ws://localhost/t1",
  }),
  codeRoots: async () => ({ git: true, worktrees: [] }),
  forgetPersonKey: vi.fn(),
  personKeyProtocols: async () => ["orbyn.v1"],
}));

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    options = {};
    buffer = { active: { type: "normal", length: 0, getLine: () => undefined } };
    attachCustomKeyEventHandler() {}
    loadAddon() {}
    open() {}
    onData() { return { dispose: () => undefined }; }
    registerLinkProvider() { return { dispose: () => undefined }; }
    clear() {}
    focus() {}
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
    onDidChangeResults() { return { dispose: () => undefined }; }
  },
}));

class FakeSocket {
  static readonly OPEN = 1;
  readyState = 1;
  binaryType = "blob";
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: (() => void) | null = null;
  send() {}
  close() {}
}

class FakeResizeObserver {
  static callbacks: (() => void)[] = [];
  constructor(cb: ResizeObserverCallback) {
    FakeResizeObserver.callbacks.push(() => cb([], this));
  }
  observe() {}
  unobserve() {}
  disconnect() {}
}

const worktree: ExplorerWorktree = {
  id: "wt-main",
  path: "/app",
  branch: "main",
  name: "app",
  checkout_revision: "rev",
  is_main: true,
  detached: false,
  head: "abc",
  is_subfolder: false,
  read_only: false,
  read_only_reason: null,
  dirty: null,
  threads: [],
};

let seq = 0;

beforeEach(() => {
  window.localStorage.clear();
  window.sessionStorage.clear();
  FakeResizeObserver.callbacks.length = 0;
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("ResizeObserver", FakeResizeObserver);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Workbench + CodeTerminal integration regressions", () => {
  it("lets Escape dismiss terminal search and inline rename on narrow viewports before closing the terminal", async () => {
    state.layout = "small";
    const session = sessionFor({ projectId: `wb-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    session.store.setState({ tool: null, terminal: true });

    render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={() => undefined} />);
    await screen.findByRole("tab", { name: "zsh" });
    await act(async () => {});

    // Escape inside .term-search closes search while keeping the terminal open.
    fireEvent.click(screen.getByRole("button", { name: "Search terminal" }));
    const searchInput = await screen.findByRole("textbox", { name: "Search the terminal" });
    searchInput.focus();
    fireEvent.keyDown(searchInput, { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "Search the terminal" })).toBeNull();
    expect(session.store.getState().terminal).toBe(true);
    expect(screen.getByRole("region", { name: "Terminal" })).toBeVisible();

    // Escape inside .code-pty-rename-input cancels rename while keeping the terminal open.
    fireEvent.click(screen.getByRole("button", { name: "Rename terminal" }));
    const renameInput = await screen.findByRole("textbox", { name: "Terminal name" });
    renameInput.focus();
    fireEvent.keyDown(renameInput, { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "Terminal name" })).toBeNull();
    expect(session.store.getState().terminal).toBe(true);

    // Escape outside search/rename dismisses the narrow terminal overlay.
    const tab = screen.getByRole("tab", { name: "zsh" });
    tab.focus();
    fireEvent.keyDown(tab, { key: "Escape" });
    expect(session.store.getState().terminal).toBe(false);
  });

  it("preserves stored terminal heights above 560px on tall desktop containers once measured", async () => {
    state.layout = "wide";
    window.localStorage.setItem(TERMINAL_HEIGHT_KEY, "640");
    const session = sessionFor({ projectId: `wb-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    session.store.setState({ tool: null, terminal: true });

    render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={() => undefined} />);
    await screen.findByRole("tab", { name: "zsh" });

    const area = document.querySelector<HTMLElement>(".code-area")!;
    Object.defineProperty(area, "clientHeight", { configurable: true, value: 1000 });
    act(() => FakeResizeObserver.callbacks.forEach((fn) => fn()));

    expect(document.querySelector(".code-terminal")).toHaveStyle({ height: "640px" });
    expect(screen.getByRole("separator", { name: "Resize terminal" })).toHaveAttribute("aria-valuemax", "720");
  });
});
