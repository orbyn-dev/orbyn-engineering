import { afterEach, describe, expect, it, vi } from "vitest";
import {
  STAGED_HANDOFF_TTL_MS,
  bufferKey,
  clearStagedBuffer,
  consumeDirectoryIntent,
  hasExternalDirtyBuffers,
  hasStagedBuffer,
  listDirtyBuffers,
  registerDirtyBuffer,
  resetCodeBufferBridge,
  stageBufferHandoff,
  stageDirectoryIntent,
  subscribeDirtyBuffers,
  takeStagedBuffer,
  unregisterDirtyBuffer,
} from "./codeBufferBridge";
import { normalizeCodeLocation, parseFileLocation, toIdeOpenFileRequest } from "./codeNavigation";

afterEach(() => {
  resetCodeBufferBridge();
  vi.restoreAllMocks();
});

describe("codeNavigation helpers", () => {
  it("parses #L ranges, #L#C columns, :start-end ranges, and :line:col", () => {
    expect(parseFileLocation("src/app.ts#L10-L20")).toEqual({
      path: "src/app.ts",
      line: 10,
      endLine: 20,
      column: null,
    });
    expect(parseFileLocation("src/app.ts#L28C4")).toEqual({
      path: "src/app.ts",
      line: 28,
      endLine: null,
      column: 4,
    });
    expect(parseFileLocation("src/app.ts:4-8")).toEqual({
      path: "src/app.ts",
      line: 4,
      endLine: 8,
      column: null,
    });
    expect(parseFileLocation("src/app.ts:12:5")).toEqual({
      path: "src/app.ts",
      line: 12,
      endLine: null,
      column: 5,
    });
    expect(parseFileLocation("src/app.ts", 7)).toEqual({
      path: "src/app.ts",
      line: 7,
      endLine: null,
      column: null,
    });
  });

  it("syncs camelCase/snake_case checkout coordinates and maps them to IdeOpenFileRequest", () => {
    const normalized = normalizeCodeLocation({
      project_id: "p1",
      path: "src/main.ts",
      line: 14,
      endLine: 18,
      column: 3,
      switch_to_ide: true,
      worktreeId: "wt-2",
      repoId: "planner",
      worktreePath: "/repo/planner",
    });
    expect(normalized).toEqual({
      project_id: "p1",
      path: "src/main.ts",
      line: 14,
      endLine: 18,
      column: 3,
      switch_to_ide: true,
      worktreeId: "wt-2",
      worktree_id: "wt-2",
      repoId: "planner",
      repo_id: "planner",
      worktreePath: "/repo/planner",
      worktree_path: "/repo/planner",
    });
    expect(toIdeOpenFileRequest(normalized)).toEqual({
      project_id: "p1",
      path: "src/main.ts",
      line: 14,
      column: 3,
      switch_to_ide: true,
      worktree_id: "wt-2",
      repo_id: "planner",
      worktree_path: "/repo/planner",
    });

    // Invalid inverted range drops endLine instead of leaking it through
    const inverted = normalizeCodeLocation({
      project_id: "p1",
      path: "src/main.ts",
      line: 10,
      endLine: 5,
      column: null,
      switch_to_ide: true,
    });
    expect(inverted.endLine).toBeUndefined();
    expect("endLine" in inverted).toBe(false);
  });
});

describe("codeBufferBridge", () => {
  it("normalizes buffer keys across slashes and relative prefixes", () => {
    const a = bufferKey({
      projectId: "p1",
      repoId: "planner",
      worktreeId: "wt-1",
      path: "./src\\a.ts",
    });
    const b = bufferKey({
      projectId: "p1",
      repoId: "planner",
      worktreeId: "wt-1",
      path: "src/a.ts",
    });
    expect(a).toBe(b);
  });

  it("tracks registered external dirty buffers and guards beforeunload while any is dirty", () => {
    const changes = vi.fn();
    const unsub = subscribeDirtyBuffers(changes);

    registerDirtyBuffer({
      id: "viewer:t1:README.md",
      source: "file-viewer",
      projectId: "p1",
      worktreePath: "/repo",
      path: "README.md",
      text: "# Draft heading",
      saved: "# Original heading",
      revision: "r1",
      saving: false,
      save: async () => true,
      discard: () => undefined,
      restore: () => undefined,
    });

    expect(hasExternalDirtyBuffers()).toBe(true);
    expect(listDirtyBuffers()).toHaveLength(1);
    expect(changes).toHaveBeenCalledTimes(1);

    const dirtyEvent = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(dirtyEvent);
    expect(dirtyEvent.defaultPrevented).toBe(true);

    unregisterDirtyBuffer("viewer:t1:README.md");
    expect(hasExternalDirtyBuffers()).toBe(false);

    const cleanEvent = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(cleanEvent);
    expect(cleanEvent.defaultPrevented).toBe(false);
    unsub();
  });

  it("stages and consumes a one-shot dirty buffer handoff matching worktree coordinates", () => {
    const onTransferred = vi.fn();
    stageBufferHandoff({
      projectId: "p1",
      repoId: "planner",
      worktreePath: "/repo/planner/",
      path: "notes.txt",
      text: "unsaved text",
      saved: "saved text",
      revision: "r4",
      onTransferred,
    });

    // Different worktreePath must not steal the staged draft.
    expect(
      takeStagedBuffer(
        { projectId: "p1", repoId: "planner", worktreeId: "wt-other", worktreePath: "/repo/other" },
        "notes.txt",
      ),
    ).toBeNull();
    expect(onTransferred).not.toHaveBeenCalled();

    const taken = takeStagedBuffer(
      { projectId: "p1", repoId: "planner", worktreeId: "wt-1", worktreePath: "/repo/planner" },
      "./notes.txt",
    );
    expect(taken).toEqual({
      text: "unsaved text",
      saved: "saved text",
      revision: "r4",
      onTransferred,
    });
    taken?.onTransferred?.();
    expect(onTransferred).toHaveBeenCalledTimes(1);

    // One-shot consumption
    expect(
      takeStagedBuffer(
        { projectId: "p1", repoId: "planner", worktreeId: "wt-1", worktreePath: "/repo/planner" },
        "notes.txt",
      ),
    ).toBeNull();
  });

  it("isolates staged drafts and directory intents across worktrees sharing the same path and expires stale entries", () => {
    const t0 = 1_000_000;
    stageBufferHandoff(
      { projectId: "p1", worktreeId: "wt-1", worktreePath: "/repo/wt-1", path: "src/index.ts", text: "draft-1", saved: "a", revision: "r1" },
      t0,
    );
    stageBufferHandoff(
      { projectId: "p1", worktreeId: "wt-2", worktreePath: "/repo/wt-2", path: "src/index.ts", text: "draft-2", saved: "a", revision: "r1" },
      t0,
    );
    expect(takeStagedBuffer({ projectId: "p1", worktreeId: "wt-1", worktreePath: "/repo/wt-1" }, "src/index.ts", t0 + 100)?.text).toBe("draft-1");
    expect(takeStagedBuffer({ projectId: "p1", worktreeId: "wt-2", worktreePath: "/repo/wt-2" }, "src/index.ts", t0 + 100)?.text).toBe("draft-2");

    // TTL expiry drops stranded drafts cleanly
    stageBufferHandoff(
      { projectId: "p1", worktreeId: "wt-1", path: "src/stale.ts", text: "old", saved: "a", revision: "r1" },
      t0,
    );
    expect(hasStagedBuffer({ projectId: "p1", worktreeId: "wt-1" }, "src/stale.ts", t0 + STAGED_HANDOFF_TTL_MS + 1)).toBe(false);

    // clearStagedBuffer drops on navigation failure
    stageBufferHandoff(
      { projectId: "p1", worktreeId: "wt-1", path: "src/fail.ts", text: "failed", saved: "a", revision: "r1" },
      t0,
    );
    clearStagedBuffer({ projectId: "p1", worktreeId: "wt-1", path: "src/fail.ts" });
    expect(hasStagedBuffer({ projectId: "p1", worktreeId: "wt-1" }, "src/fail.ts", t0)).toBe(false);

    // Multi-worktree directory intents stay isolated by checkout scope
    stageDirectoryIntent({ project_id: "p1", worktreeId: "wt-1", worktreePath: "/repo/wt-1", path: "src", line: null, column: null, switch_to_ide: true, directory: true }, t0);
    stageDirectoryIntent({ project_id: "p1", worktreeId: "wt-2", worktreePath: "/repo/wt-2", path: "src", line: null, column: null, switch_to_ide: true, directory: true }, t0);
    expect(consumeDirectoryIntent({ projectId: "p1", worktreeId: "wt-3", worktreePath: "/repo/wt-3" }, "src", t0)).toBe(false);
    expect(consumeDirectoryIntent({ projectId: "p1", worktreeId: "wt-1", worktreePath: "/repo/wt-1" }, "src", t0)).toBe(true);
    expect(consumeDirectoryIntent({ projectId: "p1", worktreeId: "wt-2", worktreePath: "/repo/wt-2" }, "src", t0)).toBe(true);
  });

  it("stages and consumes directory-open intent once per matching root", () => {
    stageDirectoryIntent({
      project_id: "p1",
      worktreeId: "wt-1",
      worktreePath: "/repo",
      path: "src/components/",
      line: null,
      column: null,
      switch_to_ide: true,
      directory: true,
    });

    expect(consumeDirectoryIntent({ projectId: "p1", worktreeId: "wt-2" }, "src/components")).toBe(false);
    expect(consumeDirectoryIntent({ projectId: "p1", worktreeId: "wt-1" }, "src/components")).toBe(true);
    expect(consumeDirectoryIntent({ projectId: "p1", worktreeId: "wt-1" }, "src/components")).toBe(false);
  });
});
