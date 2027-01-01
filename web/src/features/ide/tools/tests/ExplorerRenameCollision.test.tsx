import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../../api/types";
import { remember } from "../../session/codeRecovery";
import { evictSession, pruneProjectSessions, rootKey, sessionFor, type CodeSession } from "../../session/codeSession";
import { ExplorerTool } from "../CodeTools";
import { remapRenamedPaths } from "../explorer/explorerRename";

const api = vi.hoisted(() => ({
  tree: vi.fn(),
  read: vi.fn(),
  save: vi.fn(),
  fileAction: vi.fn(),
  openOutside: vi.fn(),
}));
vi.mock("../../api", () => ({ checkoutApi: () => api }));

let seq = 0;

function makeFile(path: string, content: string, revision = "r1"): FileContent {
  return {
    path,
    content,
    revision,
    read_only: false,
    size: content.length,
    max_bytes: 10 * 1024 * 1024,
    binary: false,
    truncated: false,
  };
}

function nextRoot() {
  return { projectId: "ux953-" + ++seq, worktreeId: "main", revision: "rev" };
}

async function openExplorer(root = nextRoot()) {
  const session = sessionFor(root);
  render(<ExplorerTool session={session} reveal={vi.fn()} locked={false} />);
  await screen.findByRole("button", { name: "a.ts" });
  return session;
}

async function submitRename(entryName: string, destination: string) {
  fireEvent.click(screen.getByRole("button", { name: entryName }));
  fireEvent.click(screen.getByRole("button", { name: "Rename or move" }));
  const input = await screen.findByRole("textbox", { name: /^Rename / });
  fireEvent.change(input, { target: { value: destination } });
  await act(async () => {
    fireEvent.keyDown(input, { key: "Enter" });
  });
  return input;
}

function createTransfer() {
  const values = new Map<string, string>();
  return {
    get types() { return [...values.keys()]; },
    setData(type: string, value: string) { values.set(type, value); },
    getData(type: string) { return values.get(type) ?? ""; },
  };
}

beforeEach(() => {
  vi.resetAllMocks();
  sessionStorage.clear();
  api.tree.mockImplementation(async (folder: string) => ({
    entries: folder === "src"
      ? [{ path: "src/item.ts", name: "item.ts", kind: "file" }]
      : folder === "dst"
        ? []
        : [
            { path: "src", name: "src", kind: "directory" },
            { path: "dst", name: "dst", kind: "directory" },
            { path: "a.ts", name: "a.ts", kind: "file" },
          ],
  }));
  api.read.mockImplementation(async (path: string) => makeFile(path, "saved"));
  api.fileAction.mockResolvedValue({});
  api.openOutside.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  pruneProjectSessions(new Set());
  sessionStorage.clear();
});

describe("remapRenamedPaths collision & split-pane boundaries", () => {
  for (const directory of [false, true]) {
    for (const order of ["source-first", "destination-first", "no-collision"] as const) {
      it(`preserves unsaved destination content during remap (directory=${directory}, order=${order})`, () => {
        const suffix = directory ? "/item.ts" : "";
        const from = "a" + suffix;
        const to = "b" + suffix;
        const a = { file: makeFile(from, "source"), text: "source", pinned: true };
        const b = {
          file: makeFile(to, "old"),
          text: "new unsaved",
          pinned: true,
          conflictKind: "deleted_on_disk" as const,
        };
        const docs = order === "source-first" ? [a, b] : order === "destination-first" ? [b, a] : [a];
        const state = { docs, active: from, second: order === "no-collision" ? null : to, expanded: [], closedTabs: [] };
        const positions = new Map([[from, { line: 2, column: 3 }], [to, { line: 9, column: 4 }]]);
        const stub = {
          positions,
          store: { getState: () => state, setState: (next: object) => Object.assign(state, next) },
        } as unknown as CodeSession;

        const remapped = remapRenamedPaths(stub, "a", "b", directory);
        if (order === "no-collision") {
          expect(remapped).toBe(true);
          expect(state.docs.map((d) => d.file.path)).toEqual([to]);
          expect(state.active).toBe(to);
          expect(positions.get(to)).toEqual({ line: 2, column: 3 });
        } else {
          expect(remapped).toBe(false);
          expect(state.docs.map((d) => d.text)).toContain("new unsaved");
          expect(state.docs.map((d) => d.text)).toContain("source");
          expect(state.active).toBe(from);
          expect(state.second).toBe(to);
          expect(positions.get(to)).toEqual({ line: 9, column: 4 });
        }
      });
    }
  }

  it("remaps non-colliding siblings and split-pane targets without collapsing active split", () => {
    const docs = [
      { file: makeFile("a/item.ts", "src-item"), text: "src-item", pinned: true },
      { file: makeFile("a/other.ts", "src-other"), text: "src-other", pinned: true },
      { file: makeFile("b/item.ts", "old"), text: "new unsaved", pinned: true, conflictKind: "deleted_on_disk" as const },
    ];
    const state = { docs, active: "a/other.ts", second: "b/item.ts", expanded: ["a"], closedTabs: [] };
    const stub = {
      positions: new Map(),
      store: { getState: () => state, setState: (next: object) => Object.assign(state, next) },
    } as unknown as CodeSession;

    expect(remapRenamedPaths(stub, "a", "b", true)).toBe(true);
    expect(state.docs.map((d) => [d.file.path, d.text])).toEqual([
      ["a/item.ts", "src-item"],
      ["b/other.ts", "src-other"],
      ["b/item.ts", "new unsaved"],
    ]);
    expect(state.active).toBe("b/other.ts");
    expect(state.second).toBe("b/item.ts");

    const splitDocs = [
      { file: makeFile("c.ts", "c"), text: "c", pinned: true },
      { file: makeFile("x.ts", "x"), text: "x", pinned: true },
    ];
    const splitState = { docs: splitDocs, active: "c.ts", second: "x.ts", expanded: [], closedTabs: [] };
    const splitStub = {
      positions: new Map(),
      store: { getState: () => splitState, setState: (next: object) => Object.assign(splitState, next) },
    } as unknown as CodeSession;
    expect(remapRenamedPaths(splitStub, "x.ts", "y.ts", false)).toBe(true);
    expect(splitState.active).toBe("c.ts");
    expect(splitState.second).toBe("y.ts");
  });

  it("protects a pending restoring draft at the destination from a clean source remap", () => {
    const state = {
      docs: [{ file: makeFile("a.ts", "source"), text: "source", pinned: true }],
      active: "a.ts",
      second: null,
      expanded: [],
      closedTabs: [],
    };
    const stub = {
      positions: new Map(),
      restoringDrafts: () => [{
        file: { ...makeFile("b.ts", "", ""), read_only: true },
        text: "restoring draft",
        pinned: true,
        recoveryBase: "r1",
      }],
      store: { getState: () => state, setState: (next: object) => Object.assign(state, next) },
    } as unknown as CodeSession;

    expect(remapRenamedPaths(stub, "a.ts", "b.ts", false)).toBe(false);
    expect(state.docs.map((d) => d.file.path)).toEqual(["a.ts"]);
    expect(state.active).toBe("a.ts");
  });
});

describe("Explorer rename guard, recovery, and refusals", () => {
  for (const directory of [false, true]) {
    for (const order of ["source-first", "destination-first"] as const) {
      it(`blocks ${directory ? "directory" : "file"} move onto deleted-on-disk dirty destination (${order})`, async () => {
        const session = await openExplorer();
        const from = directory ? "src/item.ts" : "a.ts";
        const to = directory ? "dst/item.ts" : "dst/a.ts";
        await act(async () => {
          if (order === "source-first") {
            await session.open(from, true);
            await session.open(to, true);
          } else {
            await session.open(to, true);
            await session.open(from, true);
          }
          session.update(to, { text: "new unsaved", conflictKind: "deleted_on_disk" });
          session.store.setState({ active: from, second: to });
        });

        const input = await submitRename(directory ? "src" : "a.ts", directory ? "dst" : "dst/a.ts");
        expect(api.fileAction).not.toHaveBeenCalled();
        expect(await screen.findByRole("alert")).toHaveTextContent(/destination/i);
        expect(session.find(to)).toMatchObject({ text: "new unsaved", conflictKind: "deleted_on_disk" });
        expect(session.find(from)?.text).toBe("saved");
        expect(session.store.getState()).toMatchObject({ active: from, second: to });

        fireEvent.change(input, { target: { value: directory ? "renamed" : "c.ts" } });
        await act(async () => {
          fireEvent.keyDown(input, { key: "Enter" });
        });
        expect(api.fileAction).toHaveBeenCalledWith({
          action: "move",
          path: directory ? "src" : "a.ts",
          destination: directory ? "renamed" : "c.ts",
        });
        expect(session.find(to)?.text).toBe("new unsaved");
      });
    }
  }

  it("blocks drag-drop move onto a deleted-on-disk dirty destination and blocks moves onto restoring drafts", async () => {
    const session = await openExplorer();
    await act(async () => {
      await session.open("dst/a.ts", true);
      session.update("dst/a.ts", { text: "unsaved drop target", conflictKind: "deleted_on_disk" });
    });
    const transfer = createTransfer();
    fireEvent.dragStart(screen.getByRole("button", { name: "a.ts" }), { dataTransfer: transfer });
    fireEvent.drop(screen.getByRole("button", { name: "dst" }), { dataTransfer: transfer });
    expect(api.fileAction).not.toHaveBeenCalled();
    expect(await screen.findByRole("alert")).toHaveTextContent(/destination/i);
    expect(session.find("dst/a.ts")?.text).toBe("unsaved drop target");

    const root = nextRoot();
    const session2 = sessionFor(root);
    remember(rootKey(root), { active: "a.ts", tabs: [{ path: "dst/item.ts", text: "restoring draft", base: "r1" }] });
    let release!: () => void;
    api.read.mockImplementation(async (path: string) => (
      path === "dst/item.ts"
        ? new Promise<FileContent>((resolve) => { release = () => resolve(makeFile(path, "saved")); })
        : makeFile(path, "saved")
    ));
    const recovery = session2.restore();
    try {
      cleanup();
      render(<ExplorerTool session={session2} reveal={vi.fn()} locked={false} />);
      await screen.findByRole("button", { name: "src" });
      await submitRename("src", "dst");
      expect(api.fileAction).not.toHaveBeenCalled();
      expect(await screen.findByRole("alert")).toHaveTextContent(/destination/i);
    } finally {
      await act(async () => {
        release();
        await recovery;
      });
    }
    expect(session2.find("dst/item.ts")?.text).toBe("restoring draft");
  });

  it("preserves both buffers and recovers the destination draft after a late in-flight collision", async () => {
    const root = nextRoot();
    const session = await openExplorer(root);
    await session.restore();
    await act(async () => {
      await session.open("a.ts", true);
    });
    let resolveMove!: () => void;
    api.fileAction.mockImplementationOnce(
      () => new Promise<void>((resolve) => { resolveMove = resolve; }),
    );
    await submitRename("a.ts", "b.ts");
    expect(api.fileAction).toHaveBeenCalledWith({ action: "move", path: "a.ts", destination: "b.ts" });

    await act(async () => {
      await session.open("b.ts", true);
      session.update("b.ts", { text: "late dirty draft", conflictKind: "deleted_on_disk" });
      session.store.setState({ active: "a.ts", second: "b.ts" });
      resolveMove();
    });

    expect(await screen.findByRole("alert")).toHaveTextContent(/kept unsaved destination edits/i);
    expect(session.find("b.ts")).toMatchObject({ text: "late dirty draft", conflictKind: "deleted_on_disk" });
    expect(session.find("a.ts")?.text).toBe("saved");

    session.persist();
    evictSession(root);
    api.read.mockImplementation(async (path: string) => {
      if (path === "a.ts") throw Object.assign(new Error("Missing"), { status: 404 });
      if (path === "b.ts") return makeFile("b.ts", "saved", "r2");
      return makeFile(path, "saved");
    });
    const recovered = sessionFor(root);
    await recovered.restore();
    expect(recovered.find("b.ts")).toMatchObject({ text: "late dirty draft", conflictKind: "changed_on_disk" });
    expect(recovered.store.getState().active).toBe("b.ts");
  });

  it("surfaces late collision and skips session.open when an unopened source hits an unavailableDraft destination", async () => {
    const session = await openExplorer();
    expect(session.find("a.ts")).toBeUndefined();
    let resolveMove!: () => void;
    api.fileAction.mockImplementationOnce(
      () => new Promise<void>((resolve) => { resolveMove = resolve; }),
    );
    const transfer = createTransfer();
    fireEvent.dragStart(screen.getByRole("button", { name: "a.ts" }), { dataTransfer: transfer });
    fireEvent.drop(screen.getByRole("button", { name: "dst" }), { dataTransfer: transfer });
    expect(api.fileAction).toHaveBeenCalledWith({ action: "move", path: "a.ts", destination: "dst/a.ts" });

    api.read.mockClear();
    await act(async () => {
      session.store.setState((s) => ({
        docs: [...s.docs, {
          file: { ...makeFile("dst/a.ts", "", ""), read_only: true },
          text: "late unavailable draft",
          pinned: true,
          recoveryBase: "r1",
        }],
      }));
      resolveMove();
    });

    expect(await screen.findByRole("alert")).toHaveTextContent(/kept unsaved destination edits/i);
    expect(api.read).not.toHaveBeenCalled();
    expect(session.find("dst/a.ts")).toMatchObject({ text: "late unavailable draft", recoveryBase: "r1" });
  });

  it("surfaces service refusal when destination already exists on disk for file and directory moves", async () => {
    const session = await openExplorer();
    await act(async () => {
      await session.open("a.ts", true);
      await session.open("src/item.ts", true);
    });
    api.fileAction.mockRejectedValueOnce(new Error("The destination already exists."));
    await submitRename("a.ts", "existing.ts");
    expect(await screen.findByRole("alert")).toHaveTextContent("The destination already exists.");
    expect(session.find("a.ts")?.text).toBe("saved");

    api.fileAction.mockRejectedValueOnce(new Error("The destination already exists."));
    await submitRename("src", "dst");
    expect(await screen.findByRole("alert")).toHaveTextContent("The destination already exists.");
    expect(session.find("src/item.ts")?.text).toBe("saved");
    await waitFor(() => expect(api.fileAction).toHaveBeenCalledTimes(2));
  });
});
