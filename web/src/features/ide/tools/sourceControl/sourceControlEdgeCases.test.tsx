import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { dataChanged } from "../../../../api/shell";
import type { FileContent } from "../../../../api/types";
import type { ExplorerWorktree } from "../../../../generated/ExplorerWorktree";
import type { FileDiff } from "../../../../generated/FileDiff";
import { startDataRefresh } from "../../../../lib/dataRefresh";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api as globalApi } from "../../../../api/client";
import type { Thread } from "../../../../api/types";
import { Workbench } from "../../Workbench";
import { pruneProjectSessions, sessionFor, type CodeSession } from "../../session/codeSession";
import { ConflictResolverPane } from "./ConflictResolverPane";
import { CONFLICT_PREVIEW_LINES } from "./conflictDiff";
import { DiffViewerPane, LARGE_DIFF_BYTES } from "./DiffViewerPane";
import { sourceControlApi } from "./sourceControlApi";

const apiMocks = vi.hoisted(() => ({
  tree: vi.fn(),
  read: vi.fn(),
  save: vi.fn(),
  search: vi.fn(),
  diff: vi.fn(),
  stage: vi.fn(),
  fileAction: vi.fn(),
  openOutside: vi.fn(),
}));

const scmMocks = vi.hoisted(() => ({
  listBranches: vi.fn(),
  switchBranch: vi.fn(),
  refreshVcsStatus: vi.fn(),
  runGitAction: vi.fn(),
}));

vi.mock("../../api", () => ({ checkoutApi: () => apiMocks, codeRoots: vi.fn() }));
vi.mock("../../../../lib/useLayout", () => ({ useLayoutWidth: () => "wide" }));
vi.mock("../useFileHandoff", () => ({
  useFileHandoff: () => ({ target: undefined, running: false, attach: vi.fn(), outside: vi.fn() }),
}));
vi.mock("../../CodeEditor", () => ({
  CodeEditor: ({ session, doc }: { session: CodeSession; doc: { file: FileContent; text: string } }) => (
    <textarea
      aria-label={doc.file.path}
      value={doc.text}
      onChange={(e) => session.update(doc.file.path, { text: e.target.value, pinned: true })}
    />
  ),
}));

const SAMPLE_PATCH = [
  "diff --git a/src/a.ts b/src/a.ts",
  "--- a/src/a.ts",
  "+++ b/src/a.ts",
  "@@ -1,2 +1,2 @@",
  "-const a = 1;",
  "+const a = 2;",
  " export { a };",
].join("\n");

const baseRow: ExplorerWorktree = {
  id: "wt-main",
  path: "/workspace",
  branch: "main",
  name: "app",
  checkout_revision: "rev",
  is_main: true,
  detached: false,
  head: "abc1234",
  is_subfolder: false,
  read_only: false,
  read_only_reason: null,
  dirty: null,
  threads: [{ id: "t-1", title: "Session", running: false }],
};

const makeFile = (path: string, content = "const a = 2;\nexport { a };\n", overrides: Partial<FileContent> = {}): FileContent => ({
  path,
  content,
  revision: "r1",
  read_only: false,
  size: content.length,
  max_bytes: 1024 * 1024,
  binary: false,
  truncated: false,
  ...overrides,
});

const makeDiff = (path = "src/a.ts", overrides: Partial<FileDiff> = {}): FileDiff => ({
  path,
  status: "modified",
  additions: 1,
  deletions: 1,
  patch: SAMPLE_PATCH,
  ...overrides,
});

let seq = 0;

beforeEach(() => {
  vi.resetAllMocks();
  vi.spyOn(sourceControlApi, "listBranches").mockImplementation(scmMocks.listBranches);
  vi.spyOn(sourceControlApi, "switchBranch").mockImplementation(scmMocks.switchBranch);
  vi.spyOn(sourceControlApi, "refreshVcsStatus").mockImplementation(scmMocks.refreshVcsStatus);
  vi.spyOn(sourceControlApi, "runGitAction").mockImplementation(scmMocks.runGitAction);

  useUi.setState({ diffLayout: "stacked", diffWrapLines: true });
  apiMocks.tree.mockResolvedValue({ entries: [] });
  apiMocks.read.mockImplementation(async (path: string) => makeFile(path));
  apiMocks.save.mockImplementation(async ({ path, content }) => makeFile(path, content, { revision: "r2" }));
  apiMocks.diff.mockResolvedValue([]);
  apiMocks.stage.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  pruneProjectSessions(new Set());
});

describe("SourceControl Round-2 hardening regressions", () => {
  it("requires a fresh opt-in when the patch changes at the same path", () => {
    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    const view = (suffix: string) => (
      <DiffViewerPane session={session} diff={makeDiff("src/a.ts", { patch: `${SAMPLE_PATCH}\n+${"x".repeat(LARGE_DIFF_BYTES)}${suffix}\n` })}
        diffScope="worktree" otherScopeAvailable={false} locked={false} browserReadOnly={false}
        onSelectScope={vi.fn()} onAfterMutation={vi.fn()} onJumpToLine={vi.fn()} onOpenFile={vi.fn()} onClose={vi.fn()} />
    );
    const { rerender } = render(view("first"));
    fireEvent.click(screen.getByText("Load full diff"));
    rerender(view("first"));
    expect(screen.queryByText("Load full diff")).toBeNull();
    rerender(view("second"));
    expect(screen.getByText("Load full diff")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Revert hunk" })).toBeNull();
  });

  it("preserves stageAll action errors across partial bumpSessionVersion and live explorer refreshes", async () => {
    const projectId = `err-keep-${++seq}`;
    const session = sessionFor({ projectId, worktreeId: "wt-main", revision: "rev" });
    const fileA = makeDiff("src/a.ts");
    const fileB = makeDiff("src/b.ts");
    let staged: FileDiff[] = [];
    let worktree: FileDiff[] = [fileA, fileB];

    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "staged" ? staged : worktree));
    apiMocks.stage.mockImplementation(async ({ path }: { path: string }) => {
      if (path === "src/a.ts") {
        worktree = [fileB];
        staged = [fileA];
        return;
      }
      throw new Error("Permission denied on src/b.ts");
    });

    session.store.setState({ tool: "Source Control" });
    const stopRefresh = startDataRefresh();
    try {
      render(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
      fireEvent.click(await screen.findByRole("button", { name: "Stage all changes" }));

      expect(await screen.findByRole("alert")).toHaveTextContent("Permission denied on src/b.ts");
      expect(await screen.findByText("Staged Changes")).toBeVisible();

      // Live explorer event refreshes diffs without erasing the action error!
      const callsBefore = apiMocks.diff.mock.calls.length;
      act(() => { dataChanged(`explorer:${projectId}`); });
      await waitFor(() => expect(apiMocks.diff.mock.calls.length).toBeGreaterThan(callsBefore));
      expect(screen.getByRole("alert")).toHaveTextContent("Permission denied on src/b.ts");

      // Commit composer also shows honest checkout-wide commit note whenever unstaged files exist.
      expect(screen.getByText("Commits all changes in this checkout.")).toBeVisible();
    } finally {
      stopRefresh();
    }
  });

  it("disables Fetch status on secondary repositories and checks out local tracking names for remote branches", async () => {
    const session = sessionFor({ projectId: `sec-${++seq}`, repoId: "repo-2", worktreeId: "wt-main", revision: "rev" });
    apiMocks.diff.mockResolvedValue([]);
    scmMocks.listBranches.mockResolvedValue([
      { name: "main", current: true, remote: false },
      { name: "origin/main", current: false, remote: true },
      { name: "origin/release-2", current: false, remote: true },
    ]);
    scmMocks.switchBranch.mockResolvedValue(undefined);
    session.store.setState({ tool: "Source Control" });

    render(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(await screen.findByText("Working tree clean")).toBeVisible();

    const fetchBtn = screen.getByRole("button", { name: "Fetch status" });
    expect(fetchBtn).toBeDisabled();
    fireEvent.click(fetchBtn);
    expect(scmMocks.refreshVcsStatus).not.toHaveBeenCalled();

    // Remote branch already present locally is disabled; remote-only strips remote prefix to switch local tracking branch.
    const branchBtn = screen.getByRole("button", { name: /main/i, expanded: false });
    fireEvent.click(branchBtn);
    expect(branchBtn).toHaveAttribute("aria-expanded", "true");
    const remoteMain = await screen.findByRole("button", { name: "origin/main" });
    expect(remoteMain).toBeDisabled();
    const remoteRelease = screen.getByRole("button", { name: "origin/release-2" });
    expect(remoteRelease).toBeEnabled();
    fireEvent.click(remoteRelease);
    await waitFor(() => expect(scmMocks.switchBranch).toHaveBeenCalledWith("t-1", "release-2", "repo-2"));
  });

  it("suppresses Chat comment hotkeys (C / Shift+Arrow) in DiffViewerPane and provides working 10s Undo after Revert hunk", async () => {
    const session = sessionFor({ projectId: `hunk-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    let currentDiff: FileDiff[] = [makeDiff()];
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "worktree" ? currentDiff : []));
    apiMocks.read.mockResolvedValue(makeFile("src/a.ts", "const a = 2;\nexport { a };\n", { revision: "rev-1" }));
    apiMocks.save
      .mockResolvedValueOnce(makeFile("src/a.ts", "const a = 1;\nexport { a };\n", { revision: "rev-reverted" }))
      .mockResolvedValueOnce(makeFile("src/a.ts", "const a = 2;\nexport { a };\n", { revision: "rev-restored" }));

    session.store.setState({ tool: "Source Control" });
    const { container } = render(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
    fireEvent.click(await screen.findByTitle("src/a.ts"));

    // Pressing C or Shift+ArrowDown inside DiffPatch must NEVER open Chat review comment UI!
    const patch = container.querySelector<HTMLElement>(".d2")!;
    fireEvent.keyDown(patch, { key: "ArrowDown" });
    fireEvent.keyDown(patch, { key: "c" });
    fireEvent.keyDown(patch, { key: "ArrowDown", shiftKey: true });
    expect(screen.queryByRole("textbox", { name: /Review comment/i })).toBeNull();
    expect(screen.queryByRole("toolbar", { name: "Selection" })).toBeNull();

    // Revert hunk -> confirm -> offers working Undo revert banner that restores prior content against rev-reverted!
    currentDiff = [];
    fireEvent.click(screen.getByRole("button", { name: "Revert hunk" }));
    const dialog = screen.getByRole("dialog", { name: "Revert this hunk?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Revert hunk" }));

    const undoBtn = await screen.findByRole("button", { name: "Undo revert" });
    currentDiff = [makeDiff()];
    fireEvent.click(undoBtn);
    await waitFor(() =>
      expect(apiMocks.save).toHaveBeenLastCalledWith({
        path: "src/a.ts",
        content: "const a = 2;\nexport { a };\n",
        base_revision: "rev-reverted",
      }),
    );
  });

  it("keeps ConflictResolverPane open when Save my version fails and disables save when current.file.read_only is true", async () => {
    const session = sessionFor({ projectId: `conf-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    apiMocks.read.mockResolvedValue(makeFile("locked.ts", "base", { read_only: true }));
    await session.open("locked.ts", true);
    act(() => {
      session.update("locked.ts", {
        text: "draft v1",
        file: makeFile("locked.ts", "base", { read_only: true }),
        conflict: makeFile("locked.ts", "disk v1", { revision: "disk-r1", read_only: false }),
        conflictKind: "changed_on_disk",
      });
    });

    const { rerender } = render(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
    await waitFor(() => expect(apiMocks.read).toHaveBeenCalledTimes(2));
    fireEvent.click(await screen.findByRole("button", { name: "Compare files" }));
    expect(screen.getByRole("button", { name: "Save my version" })).toBeDisabled();

    // Unlock file and simulate save failure -> dialog must remain open with alert!
    apiMocks.read.mockResolvedValue(makeFile("locked.ts", "base", { read_only: false }));
    act(() => {
      session.update("locked.ts", {
        file: makeFile("locked.ts", "base", { read_only: false }),
        conflict: makeFile("locked.ts", "disk v1", { revision: "disk-r1", read_only: false }),
      });
    });
    rerender(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
    const saveBtn = screen.getByRole("button", { name: "Save my version" });
    expect(saveBtn).toBeEnabled();
    apiMocks.save.mockRejectedValueOnce(new Error("Disk full"));
    fireEvent.click(saveBtn);

    const dialog = await screen.findByRole("dialog", { name: "Compare locked.ts" });
    expect(dialog).toBeVisible();
    expect(await within(dialog).findByText(/Disk full/)).toBeVisible();
  });

  it("swallows AbortError quietly when post-mutation diff refresh is superseded by a live reload and keeps Undo banner across scope flip", async () => {
    const projectId = `abort-safe-${++seq}`;
    const session = sessionFor({ projectId, worktreeId: "wt-main", revision: "rev" });
    const stagedPeer = makeDiff("src/a.ts", { patch: SAMPLE_PATCH });
    let worktreeDiffs: FileDiff[] = [makeDiff("src/a.ts")];
    let resolvePendingDiff!: (rows: FileDiff[]) => void;
    let holdNextDiff = false;

    apiMocks.diff.mockImplementation((scope: string, signal?: AbortSignal) => {
      if (holdNextDiff) {
        return new Promise<FileDiff[]>((resolve, reject) => {
          signal?.addEventListener("abort", () => reject(Object.assign(new Error("Aborted"), { name: "AbortError" })), { once: true });
          resolvePendingDiff = resolve;
        });
      }
      return Promise.resolve(scope === "staged" ? [stagedPeer] : worktreeDiffs);
    });
    apiMocks.read.mockResolvedValue(makeFile("src/a.ts", "const a = 2;\nexport { a };\n", { revision: "rev-1" }));
    apiMocks.save.mockResolvedValue(makeFile("src/a.ts", "const a = 1;\nexport { a };\n", { revision: "rev-reverted" }));

    session.store.setState({ tool: "Source Control" });
    const stopRefresh = startDataRefresh();
    try {
      render(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
      const rows = await screen.findAllByTitle("src/a.ts");
      // Open worktree diff (second row, under Changes)
      fireEvent.click(rows[1]!);

      // Revert hunk on partially staged file: flips scope worktree -> staged while Undo banner survives!
      worktreeDiffs = [];
      fireEvent.click(screen.getByRole("button", { name: "Revert hunk" }));
      const confirmDialog = screen.getByRole("dialog", { name: "Revert this hunk?" });
      fireEvent.click(within(confirmDialog).getByRole("button", { name: "Revert hunk" }));
      expect(await screen.findByRole("button", { name: "Undo revert" })).toBeVisible();

      // Trigger inline Unstage file while post-mutation diff read is held, then supersede with live explorer reload!
      holdNextDiff = true;
      fireEvent.click(screen.getByRole("button", { name: "Unstage file" }));
      await waitFor(() => expect(apiMocks.stage).toHaveBeenCalledTimes(1));

      holdNextDiff = false;
      act(() => { dataChanged(`explorer:${projectId}`); });
      await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
      // Ensure aborted promise never surfaces an AbortError alert banner.
      resolvePendingDiff?.([]);
      await act(async () => {});
      expect(screen.queryByText(/Aborted/i)).toBeNull();
    } finally {
      stopRefresh();
    }
  });

  it("does not abort or starve an in-flight diff load during rapid explorer refreshes, coalescing into one trailing reload", async () => {
    const projectId = `no-starve-${++seq}`;
    const session = sessionFor({ projectId, worktreeId: "wt-main", revision: "rev" });
    const initialResolvers: Array<(rows: FileDiff[]) => void> = [];
    const initialSignals: AbortSignal[] = [];
    let callIdx = 0;

    apiMocks.diff.mockImplementation((scope: string, signal?: AbortSignal) => {
      callIdx += 1;
      if (callIdx <= 2) {
        if (signal) initialSignals.push(signal);
        return new Promise<FileDiff[]>((resolve, reject) => {
          signal?.addEventListener("abort", () => reject(Object.assign(new Error("Aborted"), { name: "AbortError" })), { once: true });
          initialResolvers.push(resolve);
        });
      }
      return Promise.resolve(scope === "worktree" ? [makeDiff("src/updated.ts")] : []);
    });

    session.store.setState({ tool: "Source Control" });
    const stopRefresh = startDataRefresh();
    try {
      const view = render(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
      expect(screen.getByText("Reading changes…")).toBeVisible();
      expect(apiMocks.diff).toHaveBeenCalledTimes(2);

      // Fire multiple passive explorer bursts + window focus (AWAKE) while initial diff is still in flight.
      vi.useFakeTimers();
      try {
        act(() => { dataChanged(`explorer:${projectId}`); });
        await act(async () => { await vi.advanceTimersByTimeAsync(240); });
        act(() => {
          dataChanged(`explorer:${projectId}`);
          window.dispatchEvent(new Event("focus"));
        });
        await act(async () => { await vi.advanceTimersByTimeAsync(240); });
      } finally {
        vi.useRealTimers();
      }

      // Initial diff load must NEVER have been aborted or replaced while in flight!
      expect(initialSignals.every((signal) => !signal.aborted)).toBe(true);
      expect(apiMocks.diff).toHaveBeenCalledTimes(2);

      // Resolve the initial diff -> UI leaves "Reading changes…", then runs ONE coalesced trailing reload.
      await act(async () => {
        initialResolvers[0]?.([]);
        initialResolvers[1]?.([makeDiff("src/initial.ts")]);
      });
      expect(await screen.findByTitle("src/updated.ts")).toBeVisible();
      expect(screen.queryByText("Reading changes…")).toBeNull();
      expect(apiMocks.diff).toHaveBeenCalledTimes(4);

      // Unmounting while a load is in flight still aborts cleanly.
      let unmountSignal: AbortSignal | undefined;
      apiMocks.diff.mockImplementation((_scope: string, signal?: AbortSignal) => {
        unmountSignal = signal;
        return new Promise<FileDiff[]>(() => undefined);
      });
      fireEvent.click(screen.getByRole("button", { name: "Refresh changes" }));
      expect(unmountSignal?.aborted).toBe(false);
      view.unmount();
      expect(unmountSignal?.aborted).toBe(true);
    } finally {
      stopRefresh();
    }
  });

  it("preserves pendingHintRef across a failed diff reload when a coalesced retry is queued", async () => {
    const projectId = `hint-retry-${++seq}`;
    const session = sessionFor({ projectId, worktreeId: "wt-main", revision: "rev" });
    const stagedDiff = makeDiff("src/a.ts");
    const worktreeDiff = makeDiff("src/a.ts");
    let staged: FileDiff[] = [];
    let worktree: FileDiff[] = [worktreeDiff];
    let rejectStageLoad!: (err: Error) => void;
    let holdFailOnce = false;

    apiMocks.diff.mockImplementation((scope: string) => {
      if (holdFailOnce) {
        if (scope === "staged") {
          return new Promise<FileDiff[]>((_resolve, reject) => { rejectStageLoad = reject; });
        }
        return Promise.resolve(worktree);
      }
      return Promise.resolve(scope === "staged" ? staged : worktree);
    });
    apiMocks.stage.mockImplementation(async () => {
      staged = [stagedDiff];
      worktree = [worktreeDiff];
      holdFailOnce = true;
    });

    session.store.setState({ tool: "Source Control" });
    const stopRefresh = startDataRefresh();
    try {
      render(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
      fireEvent.click(await screen.findByTitle("src/a.ts"));
      expect(screen.getByRole("button", { name: "Stage file" })).toBeVisible();

      // Stage from sidebar sets pendingHintRef (preferredScope: "staged") and starts a diff load that will fail.
      fireEvent.click(screen.getByRole("button", { name: "Stage src/a.ts" }));
      await waitFor(() => expect(rejectStageLoad).toBeTypeOf("function"));

      // Queue a trailing explorer reload BEFORE the in-flight load rejects.
      holdFailOnce = false;
      vi.useFakeTimers();
      try {
        act(() => { dataChanged(`explorer:${projectId}`); });
        await act(async () => { await vi.advanceTimersByTimeAsync(240); });
      } finally {
        vi.useRealTimers();
      }

      // Rejecting the first load suppresses the error and runs the coalesced retry WITH pendingHintRef intact!
      await act(async () => { rejectStageLoad(new Error("Transient git lock")); });
      expect(await screen.findByRole("button", { name: "Unstage file" })).toBeVisible();
      expect(screen.queryByText(/Transient git lock/)).toBeNull();
    } finally {
      stopRefresh();
    }
  });

  it("relocates focus to the scroll container when DiffViewerPane or ConflictResolverPane buttons unmount", async () => {
    const session = sessionFor({ projectId: `focus-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    const bigPatch = `${SAMPLE_PATCH}\n+${"x".repeat(LARGE_DIFF_BYTES + 32)}\n`;
    apiMocks.stage.mockRejectedValueOnce(new Error("Stage failed"));
    const diffView = render(
      <DiffViewerPane
        session={session}
        diff={makeDiff("src/big.ts", { patch: bigPatch })}
        diffScope="worktree"
        otherScopeAvailable={false}
        locked={false}
        browserReadOnly={false}
        onSelectScope={vi.fn()}
        onAfterMutation={vi.fn(async () => undefined)}
        onJumpToLine={vi.fn()}
        onOpenFile={vi.fn()}
        onClose={vi.fn()}
      />,
    );
    const loadFull = screen.getByRole("button", { name: "Load full diff" });
    loadFull.focus();
    fireEvent.click(loadFull);
    expect(document.querySelector(".ide-diff-scroll")).toHaveFocus();

    fireEvent.click(screen.getByRole("button", { name: "Stage file" }));
    const dismissErr = await screen.findByRole("button", { name: "Dismiss diff error" });
    dismissErr.focus();
    fireEvent.click(dismissErr);
    expect(document.querySelector(".ide-diff-scroll")).toHaveFocus();
    diffView.unmount();

    const draftLines = Array.from({ length: CONFLICT_PREVIEW_LINES + 50 }, (_, i) => `draft-${i}`).join("\n");
    const diskLines = Array.from({ length: CONFLICT_PREVIEW_LINES + 50 }, (_, i) => `disk-${i}`).join("\n");
    const current = {
      file: makeFile("src/c.ts", draftLines),
      text: draftLines,
      dirty: true,
      saving: false,
      pinned: true,
      loadedAt: 1,
    };
    render(
      <ConflictResolverPane
        session={session}
        current={current}
        conflict={makeFile("src/c.ts", diskLines, { revision: "r2" })}
        locked={false}
        browserReadOnly={false}
        onClose={vi.fn()}
      />,
    );
    const loadMore = screen.getByRole("button", { name: "Load more preview" });
    loadMore.focus();
    fireEvent.click(loadMore);
    expect(document.querySelector(".ide-conflict-rows")).toHaveFocus();
    while (screen.queryByRole("button", { name: /^Show next \d+ rows$/ })) {
      const nextBtn = screen.getByRole("button", { name: /^Show next \d+ rows$/ });
      nextBtn.focus();
      fireEvent.click(nextBtn);
    }
    expect(document.querySelector(".ide-conflict-rows")).toHaveFocus();
  });

  it("UX-428: retires an open Source Control Push/PR draft when checkout branch changes or thread disappears", async () => {
    const projectId = `scm-dialog-${++seq}`;
    const thread = { id: "t-1", project_id: projectId, title: "Session", engine: "codex" } as Thread;
    useWorkspace.setState({ threads: { "t-1": thread } });
    vi.spyOn(globalApi, "branches").mockResolvedValue([]);
    vi.spyOn(globalApi, "projectForgeIdentity").mockResolvedValue({
      provider: "github", host: "github.com", repository: "team/a", account: "red",
      rule_scope: "repository", rule_target: "team/a", rule_label: "repo", status: "ready",
      available_accounts: ["red"], problem: null, origin_id: "origin-1",
    });

    const session = sessionFor({ projectId, worktreeId: "wt-main", revision: "rev" });
    session.store.setState({ tool: "Source Control" });
    const { rerender } = render(<Workbench session={session} row={baseRow} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(await screen.findByText("Working tree clean")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Push / PR" }));
    expect(await screen.findByRole("dialog", { name: "Commit, push and create pull request" })).toBeVisible();

    // Branch change under the open draft retires the dialog cleanly.
    rerender(<Workbench session={session} row={{ ...baseRow, branch: "feat/other" }} git refreshed={0} refreshCheckout={vi.fn()} />);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Commit, push and create pull request" })).toBeNull());

    // Reopen, then switch to a threadless checkout and back: dialog must not resurrect stale.
    fireEvent.click(screen.getByRole("button", { name: "Push / PR" }));
    expect(await screen.findByRole("dialog", { name: "Commit, push and create pull request" })).toBeVisible();
    rerender(<Workbench session={session} row={{ ...baseRow, branch: "feat/other", threads: [] }} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(screen.queryByRole("dialog", { name: "Commit, push and create pull request" })).toBeNull();
    rerender(<Workbench session={session} row={{ ...baseRow, branch: "feat/other" }} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(screen.queryByRole("dialog", { name: "Commit, push and create pull request" })).toBeNull();
  });
});
