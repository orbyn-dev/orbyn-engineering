import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import { dataChanged } from "../../../api/shell";
import type { ExplorerEntry } from "../../../generated/ExplorerEntry";
import type { ExplorerTree } from "../../../generated/ExplorerTree";
import { startDataRefresh } from "../../../lib/dataRefresh";
import { checkoutApi, codeRoots } from "../api";
import { pruneProjectSessions, sessionFor } from "../session/codeSession";
import { ExplorerTool } from "../tools/CodeTools";
import { SPRING_LOAD_MS } from "../tools/useExplorerDrag";

let seq = 0;

function makeEntry(path: string, kind: ExplorerEntry["kind"], change: ExplorerEntry["change"] = null): ExplorerEntry {
  return {
    path,
    name: path.split("/").pop() ?? path,
    kind,
    change,
    size: null,
    ignored: false,
    has_changes: Boolean(change),
  };
}

function makeTree(path: string, entries: ExplorerEntry[]): ExplorerTree {
  return {
    worktree_id: "wt-main",
    path,
    read_only: false,
    changes: "ready",
    truncated: false,
    total: entries.length,
    total_at_least: false,
    entries,
  };
}

function makeSession() {
  return sessionFor({ projectId: `exp-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
}

beforeEach(() => {
  vi.restoreAllMocks();
});

afterEach(() => {
  vi.restoreAllMocks();
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  pruneProjectSessions(new Set());
});

describe("checkoutApi tree refresh & open-outside wiring", () => {
  it("defaults tree() to cached reads (no refresh=1), passes refresh=1 only when requested, and wires POST files/open-outside", async () => {
    const reqSpy = vi.spyOn(client, "request").mockResolvedValue({ entries: [] } as never);
    const api = checkoutApi({ projectId: "proj-1", worktreeId: "wt-1", revision: "rev-1" });

    await api.tree("src");
    expect(reqSpy).toHaveBeenLastCalledWith(
      "GET",
      "/api/projects/proj-1/worktrees/wt-1/tree?path=src&filter=&checkout_revision=rev-1",
      undefined,
      undefined,
    );

    await api.tree("src", undefined, "", true);
    expect(reqSpy).toHaveBeenLastCalledWith(
      "GET",
      "/api/projects/proj-1/worktrees/wt-1/tree?path=src&filter=&refresh=1&checkout_revision=rev-1",
      undefined,
      undefined,
    );

    await api.openOutside({ path: "src/app.ts", reveal: true });
    expect(reqSpy).toHaveBeenLastCalledWith(
      "POST",
      "/api/projects/proj-1/worktrees/wt-1/files/open-outside?checkout_revision=rev-1",
      { path: "src/app.ts", reveal: true },
    );
  });

  it("omits ?refresh=1 on codeRoots() by default and appends it only when explicit refresh=true is passed", async () => {
    const reqSpy = vi.spyOn(client, "request").mockResolvedValue({ project_id: "proj-1", git: true, worktrees: [] } as never);
    const ctrl = new AbortController();

    await codeRoots("proj-1");
    expect(reqSpy).toHaveBeenLastCalledWith("GET", "/api/projects/proj-1/worktrees", undefined, undefined);

    await codeRoots("proj-1", "repo-2", ctrl.signal);
    expect(reqSpy).toHaveBeenLastCalledWith("GET", "/api/projects/proj-1/worktrees?repo_id=repo-2", undefined, ctrl.signal);

    await codeRoots("proj-1", undefined, ctrl.signal, true);
    expect(reqSpy).toHaveBeenLastCalledWith("GET", "/api/projects/proj-1/worktrees?refresh=1", undefined, ctrl.signal);

    await codeRoots("proj-1", "repo-2", ctrl.signal, true);
    expect(reqSpy).toHaveBeenLastCalledWith(
      "GET",
      "/api/projects/proj-1/worktrees?refresh=1&repo_id=repo-2",
      undefined,
      ctrl.signal,
    );
  });
});

describe("Native Explorer craft, live refresh, inline ops, context menu, and drag polish", () => {
  it("renders ARIA tree semantics, FileTypeIcon, indent guides, VCS --sem-* status, Retry on error, and live SSE refresh", async () => {
    const stopRefresh = startDataRefresh();
    const session = makeSession();
    const treeSpy = vi.spyOn(session.api, "tree");
    treeSpy
      .mockRejectedValueOnce(new Error("Disk busy"))
      .mockImplementation(async (folder: string) => makeTree(
        folder,
        folder === "src"
          ? [makeEntry("src/app.tsx", "file", "modified")]
          : [makeEntry("src", "directory"), makeEntry("new.rs", "file", "added")],
      ));

    try {
      const { container } = render(
        <ExplorerTool session={session} locked={false} reveal={vi.fn()} cwd="/repo" />,
      );

      // Initial cached load fails -> explicit Retry button recovers with refresh=true
      expect(await screen.findByRole("alert")).toHaveTextContent("Disk busy");
      expect(treeSpy).toHaveBeenCalledWith("", expect.any(AbortSignal), "", false);
      fireEvent.click(screen.getByRole("button", { name: "Retry" }));

      const srcBtn = await screen.findByRole("button", { name: "src" });
      expect(treeSpy).toHaveBeenLastCalledWith("", expect.any(AbortSignal), "", true);
      expect(screen.getByRole("tree", { name: "Checkout files" })).toBeVisible();
      expect(container.querySelector('[role="treeitem"][aria-level="1"]')).not.toBeNull();
      expect(container.querySelector('[data-file-kind="rust"]')).not.toBeNull();

      // Expand src -> nested treeitem aria-level=2, indent guide, and cached read (refresh=false)
      fireEvent.click(srcBtn);
      await screen.findByRole("button", { name: /app\.tsx/ });
      expect(treeSpy).toHaveBeenLastCalledWith("src", expect.any(AbortSignal), "", false);
      expect(container.querySelector('[role="treeitem"][aria-level="2"]')).not.toBeNull();
      expect(container.querySelector(".code-tree-guide")).not.toBeNull();
      expect(container.querySelector('.code-row[data-change="modified"]')).not.toBeNull();

      // Always-available quick filter works immediately
      const filterInput = screen.getByLabelText("Filter this folder");
      expect(filterInput).toBeVisible();

      // Live SSE invalidation triggers ONE single refresh=true call (no double-fire)
      treeSpy.mockClear();
      act(() => { dataChanged(`explorer:${session.root.projectId}`); });
      await waitFor(() => {
        expect(treeSpy).toHaveBeenCalledWith("", expect.any(AbortSignal), "", true);
      });
      const rootHardCalls = treeSpy.mock.calls.filter(([f, , , r]) => f === "" && r === true);
      expect(rootHardCalls).toHaveLength(1);

      // AWAKE (window focus) performs a calm cached refresh=false without bumping session version
      const versionBeforeAwake = session.store.getState().version;
      treeSpy.mockClear();
      act(() => { window.dispatchEvent(new Event("focus")); });
      await waitFor(() => {
        expect(treeSpy).toHaveBeenCalledWith("", expect.any(AbortSignal), "", false);
      });
      expect(session.store.getState().version).toBe(versionBeforeAwake);
      expect(treeSpy.mock.calls.some(([, , , r]) => r === true)).toBe(false);
    } finally {
      stopRefresh();
    }
  });

  it("supports F2 inline rename with stem selection, Escape cancel, zero double-submit on Enter+blur, and folder rename tab hygiene", async () => {
    const session = makeSession();
    vi.spyOn(session.api, "tree").mockImplementation(async (folder: string) => makeTree(
      folder,
      folder === "src"
        ? [makeEntry("src/app.tsx", "file")]
        : [makeEntry("src", "directory"), makeEntry("index.ts", "file")],
    ));
    vi.spyOn(session.api, "read").mockImplementation(async (path: string) => ({
      path, content: "const x = 1;\n", revision: "r1", read_only: false,
      size: 13, max_bytes: 1024, binary: false, truncated: false,
    }));
    const actionSpy = vi.spyOn(session.api, "fileAction").mockResolvedValue(undefined);

    await session.open("src/app.tsx", true);
    await session.open("index.ts", true);
    session.store.setState({ active: "src/app.tsx", second: "index.ts", expanded: ["src"] });
    session.positions.set("src/app.tsx", { line: 4, column: 7 });

    render(<ExplorerTool session={session} locked={false} reveal={vi.fn()} cwd="/repo" />);
    const fileRow = await screen.findByRole("button", { name: "app.tsx" });

    // F2 triggers inline rename with stem pre-selected before ".tsx"
    fireEvent.keyDown(fileRow, { key: "F2" });
    const renameInput = (await screen.findByLabelText("Rename app.tsx")) as HTMLInputElement;
    expect(renameInput.selectionStart).toBe(0);
    expect(renameInput.selectionEnd).toBe(3);

    // Escape cancels cleanly without sending fileAction
    fireEvent.keyDown(renameInput, { key: "Escape" });
    expect(screen.queryByLabelText("Rename app.tsx")).toBeNull();
    expect(actionSpy).not.toHaveBeenCalled();

    // Folder rename updates open child tab paths, active pointer, expanded state, and cursor position without double-submit
    const srcRow = screen.getByRole("button", { name: "src" });
    fireEvent.keyDown(srcRow, { key: "F2" });
    const folderInput = await screen.findByLabelText("Rename src");
    fireEvent.change(folderInput, { target: { value: "lib" } });
    await act(async () => {
      fireEvent.keyDown(folderInput, { key: "Enter" });
      fireEvent.blur(folderInput);
    });

    expect(actionSpy).toHaveBeenCalledTimes(1);
    expect(actionSpy).toHaveBeenCalledWith({ action: "move", path: "src", destination: "lib" });
    expect(session.find("lib/app.tsx")).toBeDefined();
    expect(session.find("src/app.tsx")).toBeUndefined();
    expect(session.store.getState().active).toBe("lib/app.tsx");
    expect(session.store.getState().second).toBe("index.ts");
    expect(session.positions.get("lib/app.tsx")).toEqual({ line: 4, column: 7 });
  });

  it.each([
    ["MacIntel", "Reveal in Finder"],
    ["Win32", "Reveal in Explorer"],
    ["Linux x86_64", "Open containing folder"],
    ["Unknown", "Open containing folder"],
  ])("reveals folders and copies file paths on %s", async (platform, label) => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue(platform);
    const session = makeSession();
    vi.spyOn(session.api, "tree").mockResolvedValue(
      makeTree("", [makeEntry("src", "directory"), makeEntry("main.go", "file")]),
    );
    const openOutsideSpy = vi.spyOn(session.api, "openOutside").mockResolvedValue(undefined);
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    render(<ExplorerTool session={session} locked={false} reveal={vi.fn()} cwd="/workspace" />);
    const srcRow = await screen.findByRole("button", { name: "src" });

    // Folder right-click menu offers New File, New Folder, Rename, Delete, Copy Path, Reveal
    fireEvent.contextMenu(srcRow, { clientX: 20, clientY: 30 });
    expect(screen.getByRole("menuitem", { name: "New File" })).toBeEnabled();
    expect(screen.getByRole("menuitem", { name: "New Folder" })).toBeEnabled();
    expect(screen.getByRole("menuitem", { name: /Rename/ })).toBeEnabled();
    expect(screen.getByRole("menuitem", { name: "Delete" })).toBeEnabled();
    const reveal = screen.getByRole("menuitem", { name: label });
    fireEvent.keyDown(screen.getByRole("menu", { name: "Folder" }), { key: "End" });
    expect(reveal).toHaveFocus();
    fireEvent.click(reveal);
    expect(openOutsideSpy).toHaveBeenCalledWith({ path: "src", reveal: true });

    // File right-click Copy Path uses absolute checkout path
    const fileRow = screen.getByRole("button", { name: "main.go" });
    fireEvent.contextMenu(fileRow, { clientX: 25, clientY: 45 });
    fireEvent.click(screen.getByRole("menuitem", { name: "Copy Path" }));
    expect(writeText).toHaveBeenCalledWith("/workspace/main.go");
  });

  it("spring-loads collapsed folders after 550ms drag hover and cleans up timer on leave", async () => {
    vi.useFakeTimers();
    const session = makeSession();
    vi.spyOn(session.api, "tree").mockImplementation(async (folder: string) => makeTree(
      folder,
      folder ? [] : [makeEntry("src", "directory"), makeEntry("a.ts", "file")],
    ));

    render(<ExplorerTool session={session} locked={false} reveal={vi.fn()} />);
    await act(async () => { await Promise.resolve(); });
    const fileRow = screen.getByRole("button", { name: "a.ts" });
    const folderRow = screen.getByRole("button", { name: "src" });

    const values = new Map<string, string>();
    const dataTransfer = {
      get types() { return [...values.keys()]; },
      setData(k: string, v: string) { values.set(k, v); },
      getData(k: string) { return values.get(k) ?? ""; },
    };

    fireEvent.dragStart(fileRow, { dataTransfer });
    fireEvent.dragOver(folderRow, { dataTransfer });
    expect(folderRow).toHaveAttribute("data-drop-target", "true");

    // Leaving before 550ms cancels spring-load
    act(() => { vi.advanceTimersByTime(300); });
    fireEvent.dragLeave(folderRow);
    act(() => { vi.advanceTimersByTime(SPRING_LOAD_MS); });
    expect(session.store.getState().expanded).not.toContain("src");

    // Hovering full 550ms expands collapsed folder automatically
    fireEvent.dragOver(folderRow, { dataTransfer });
    act(() => { vi.advanceTimersByTime(SPRING_LOAD_MS); });
    expect(session.store.getState().expanded).toContain("src");
  });

  it("validates inline paths client-side, avoids blur focus traps on error, respects tree.read_only, and preserves refresh=true under StrictMode", async () => {
    const session = makeSession();
    const actionSpy = vi.spyOn(session.api, "fileAction").mockResolvedValue(undefined);
    const treeSpy = vi.spyOn(session.api, "tree").mockResolvedValue(
      makeTree("", [makeEntry("a.ts", "file")]),
    );

    render(<StrictMode><ExplorerTool session={session} locked={false} reveal={vi.fn()} /></StrictMode>);
    await screen.findByRole("button", { name: "a.ts" });

    // StrictMode abort+remount on explicit refresh still delivers refresh=true to the surviving mount
    treeSpy.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Refresh files" }));
    await waitFor(() => {
      expect(treeSpy).toHaveBeenLastCalledWith("", expect.any(AbortSignal), "", true);
    });

    // Invalid relative path shows inline error; blurring cancels cleanly instead of trapping focus
    fireEvent.click(screen.getByRole("button", { name: "New file" }));
    const input = await screen.findByRole("textbox", { name: "New file name" });
    fireEvent.change(input, { target: { value: "../escape.ts" } });
    await act(async () => { fireEvent.keyDown(input, { key: "Enter" }); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Path segments cannot be empty, '.', or '..'.");
    expect(actionSpy).not.toHaveBeenCalled();

    fireEvent.blur(input);
    expect(screen.queryByRole("textbox", { name: "New file name" })).toBeNull();
    expect(actionSpy).not.toHaveBeenCalled();

    // When tree reports read_only=true, toolbar mutation buttons disable and F2 does not start rename
    treeSpy.mockResolvedValue({ ...makeTree("", [makeEntry("a.ts", "file")]), read_only: true });
    fireEvent.click(screen.getByRole("button", { name: "Refresh files" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "New file" })).toBeDisabled());
    const fileRow = screen.getByRole("button", { name: "a.ts" });
    fireEvent.keyDown(fileRow, { key: "F2" });
    expect(screen.queryByRole("textbox", { name: "Rename a.ts" })).toBeNull();
  });
});
