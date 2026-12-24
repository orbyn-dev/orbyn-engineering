import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import * as ideApi from "../api";
import {
  hasStagedBuffer,
  registerDirtyBuffer,
  resetCodeBufferBridge,
  stageBufferHandoff,
  stageDirectoryIntent,
  uniqueExternalDirtyBuffers,
  unregisterDirtyBuffer,
} from "./codeBufferBridge";
import { dirty, hasConflict, hasUnsavedCode, sessionFor } from "./codeSession";

const root = (worktreeId = "wt-bridge"): ideApi.CodeRoot => ({
  projectId: "p-bridge",
  worktreeId,
  revision: "rev-1",
});

const file = (path: string, content: string, revision = "r1"): FileContent => ({
  path,
  content,
  revision,
  size: content.length,
  binary: false,
  truncated: false,
  max_bytes: 1_048_576,
  read_only: false,
});

beforeEach(() => {
  resetCodeBufferBridge();
});

afterEach(() => {
  resetCodeBufferBridge();
  vi.restoreAllMocks();
});

describe("codeSession + codeBufferBridge integration", () => {
  it("expands Explorer folder on directory-open intent without calling api.read", async () => {
    const readSpy = vi.fn();
    vi.spyOn(ideApi, "checkoutApi").mockReturnValue({
      read: readSpy,
      tree: vi.fn(),
      save: vi.fn(),
      diff: vi.fn(),
      search: vi.fn(),
    } as never);
    const r = root("wt-dir");
    const session = sessionFor(r);
    stageDirectoryIntent({
      project_id: r.projectId,
      worktreeId: r.worktreeId,
      worktreePath: "/repo",
      path: "src/features/auth",
      line: null,
      column: null,
      switch_to_ide: true,
      directory: true,
    });

    await session.open("src/features/auth", true);

    expect(readSpy).not.toHaveBeenCalled();
    expect(session.store.getState().tool).toBe("Explorer");
    expect(session.store.getState().expanded).toEqual(
      expect.arrayContaining(["src", "src/features", "src/features/auth"]),
    );
    expect(session.store.getState().docs).toHaveLength(0);
  });

  it("seeds a staged dirty draft when opening a file in Code and flags conflict if disk revision diverged", async () => {
    const readSpy = vi
      .fn()
      .mockResolvedValueOnce(file("src/a.ts", "const x = 1;\n", "r1"))
      .mockResolvedValueOnce(file("src/b.ts", "const y = 2;\n", "r9"));
    vi.spyOn(ideApi, "checkoutApi").mockReturnValue({
      read: readSpy,
      tree: vi.fn(),
      save: vi.fn(),
      diff: vi.fn(),
      search: vi.fn(),
    } as never);
    const r = root("wt-handoff");
    const session = sessionFor(r);

    // Matching revision: seamless dirty handoff with no conflict
    const transferred = vi.fn();
    stageBufferHandoff({
      projectId: r.projectId,
      worktreeId: r.worktreeId,
      worktreePath: "/repo",
      path: "src/a.ts",
      text: "const x = 42;\n",
      saved: "const x = 1;\n",
      revision: "r1",
      onTransferred: transferred,
    });
    await session.open("src/a.ts", true);
    const docA = session.find("src/a.ts")!;
    expect(docA.text).toBe("const x = 42;\n");
    expect(dirty(docA)).toBe(true);
    expect(hasConflict(docA)).toBe(false);
    expect(transferred).toHaveBeenCalledTimes(1);

    // Diverged disk revision: draft preserved with changed_on_disk conflict
    stageBufferHandoff({
      projectId: r.projectId,
      worktreeId: r.worktreeId,
      worktreePath: "/repo",
      path: "src/b.ts",
      text: "const y = 99;\n",
      saved: "const y = 1;\n",
      revision: "r1",
    });
    await session.open("src/b.ts", true);
    const docB = session.find("src/b.ts")!;
    expect(docB.text).toBe("const y = 99;\n");
    expect(hasConflict(docB)).toBe(true);
    expect(docB.conflictKind).toBe("changed_on_disk");
    expect(docB.recoveryBase).toBe("r1");

    // Clean up tabs so other tests see zero unsaved code
    session.close("src/a.ts", false);
    session.close("src/b.ts", false);
  });

  it("transfers a staged dirty draft onto an already-open clean tab after checking fresh disk revision", async () => {
    const readSpy = vi
      .fn()
      .mockResolvedValueOnce(file("src/open.ts", "clean\n", "r1"))
      .mockResolvedValueOnce(file("src/open.ts", "disk changed\n", "r2"));
    vi.spyOn(ideApi, "checkoutApi").mockReturnValue({
      read: readSpy,
      tree: vi.fn(),
      save: vi.fn(),
      diff: vi.fn(),
      search: vi.fn(),
    } as never);
    const r = root("wt-existing");
    const session = sessionFor(r);

    await session.open("src/open.ts", true);
    expect(dirty(session.find("src/open.ts")!)).toBe(false);

    stageBufferHandoff({
      projectId: r.projectId,
      worktreeId: r.worktreeId,
      worktreePath: "/repo",
      path: "src/open.ts",
      text: "edited in panel\n",
      saved: "clean\n",
      revision: "r1",
    });
    await session.open("src/open.ts", true);
    // Fresh disk read caught r1 -> r2 drift instead of trusting stale previous.file
    expect(readSpy).toHaveBeenCalledTimes(2);
    expect(session.find("src/open.ts")?.text).toBe("edited in panel\n");
    expect(hasConflict(session.find("src/open.ts")!)).toBe(true);
    expect(session.find("src/open.ts")?.conflictKind).toBe("changed_on_disk");
    session.close("src/open.ts", false);
  });

  it("clears staged draft and surfaces a notice instead of stranding or overwriting an already-dirty Code tab", async () => {
    vi.spyOn(ideApi, "checkoutApi").mockReturnValue({
      read: vi.fn().mockResolvedValue(file("src/dirty.ts", "base\n", "r1")),
      tree: vi.fn(),
      save: vi.fn(),
      diff: vi.fn(),
      search: vi.fn(),
    } as never);
    const r = root("wt-already-dirty");
    const session = sessionFor(r);

    await session.open("src/dirty.ts", true);
    session.update("src/dirty.ts", { text: "code edit\n" });

    const onTransferred = vi.fn();
    stageBufferHandoff({
      projectId: r.projectId,
      worktreeId: r.worktreeId,
      path: "src/dirty.ts",
      text: "panel edit\n",
      saved: "base\n",
      revision: "r1",
      onTransferred,
    });

    await session.open("src/dirty.ts", true);
    expect(session.find("src/dirty.ts")?.text).toBe("code edit\n");
    expect(onTransferred).not.toHaveBeenCalled();
    expect(session.store.getState().error).toContain("already has unsaved edits in Code");
    // Staged draft was cleared so closing & reopening later never silently overwrites the file
    expect(hasStagedBuffer({ projectId: r.projectId, worktreeId: r.worktreeId }, "src/dirty.ts")).toBe(false);
    session.close("src/dirty.ts", false);
  });

  it("includes external dirty buffers in hasUnsavedCode and preserves other worktrees editing the same path", () => {
    const wt1 = root("wt-1");
    expect(hasUnsavedCode()).toBe(false);

    registerDirtyBuffer({
      id: "viewer:t1:README.md",
      source: "file-viewer",
      projectId: wt1.projectId,
      worktreeId: "wt-1",
      worktreePath: "/repo/wt-1",
      path: "README.md",
      text: "# draft",
      saved: "# saved",
      revision: "r1",
      saving: false,
      save: async () => true,
      discard: () => undefined,
      restore: () => undefined,
    });
    registerDirtyBuffer({
      id: "editor:t1:src/index.ts",
      source: "file-editor",
      projectId: wt1.projectId,
      worktreeId: "wt-1",
      worktreePath: "/repo/wt-1",
      path: "src/index.ts",
      text: "wt1 edited",
      saved: "orig",
      revision: "r1",
      saving: false,
      save: async () => true,
      discard: () => undefined,
      restore: () => undefined,
    });
    registerDirtyBuffer({
      id: "editor:t2:src/index.ts",
      source: "file-editor",
      projectId: wt1.projectId,
      worktreeId: "wt-2",
      worktreePath: "/repo/wt-2",
      path: "src/index.ts",
      text: "wt2 edited",
      saved: "orig",
      revision: "r1",
      saving: false,
      save: async () => true,
      discard: () => undefined,
      restore: () => undefined,
    });

    expect(hasUnsavedCode()).toBe(true);
    const unique = uniqueExternalDirtyBuffers([
      { session: { root: wt1 }, doc: { file: file("src/index.ts", "orig"), text: "wt1 edited", pinned: true } },
    ]);
    // wt-1's src/index.ts is deduplicated, but wt-2's src/index.ts MUST remain protected!
    expect(unique.map((item) => [item.worktreeId, item.path])).toEqual([
      ["wt-1", "README.md"],
      ["wt-2", "src/index.ts"],
    ]);

    unregisterDirtyBuffer("viewer:t1:README.md");
    unregisterDirtyBuffer("editor:t1:src/index.ts");
    unregisterDirtyBuffer("editor:t2:src/index.ts");
    expect(hasUnsavedCode()).toBe(false);
  });
});
