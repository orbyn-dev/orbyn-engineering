import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { dataChanged } from "../../../api/shell";
import type { FileContent, Project } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import type { FileDiff } from "../../../generated/FileDiff";
import { startDataRefresh } from "../../../lib/dataRefresh";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Workbench } from "../Workbench";
import { pruneProjectSessions, sessionFor, type CodeSession } from "../session/codeSession";
import { computeConflictDiff, CONFLICT_PREVIEW_BYTES } from "../tools/sourceControl/conflictDiff";
import { LARGE_DIFF_BYTES, LARGE_DIFF_LINES, parseDiffLinesSafe } from "../tools/sourceControl/DiffViewerPane";
import { sourceControlApi } from "../tools/sourceControl/sourceControlApi";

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
  initProjectGit: vi.fn(),
  pullProject: vi.fn(),
  listBranches: vi.fn(),
  createBranch: vi.fn(),
  switchBranch: vi.fn(),
  refreshVcsStatus: vi.fn(),
  runGitAction: vi.fn(),
  unstageHunk: vi.fn(),
}));

vi.mock("../api", () => ({ checkoutApi: () => apiMocks, codeRoots: vi.fn() }));
vi.mock("../../../lib/useLayout", () => ({ useLayoutWidth: () => "wide" }));
vi.mock("../tools/useFileHandoff", () => ({
  useFileHandoff: () => ({ target: undefined, running: false, attach: vi.fn(), outside: vi.fn() }),
}));
vi.mock("../CodeEditor", () => ({
  CodeEditor: ({ session, doc }: { session: CodeSession; doc: { file: FileContent; text: string; jump?: { line: number; column: number } } }) => (
    <textarea
      aria-label={doc.file.path}
      data-jump-line={doc.jump?.line ?? ""}
      value={doc.text}
      onChange={(e) => session.update(doc.file.path, { text: e.target.value, pinned: true })}
    />
  ),
}));

const SAMPLE_PATCH = [
  "diff --git a/src/app.ts b/src/app.ts",
  "index 1111111..2222222 100644",
  "--- a/src/app.ts",
  "+++ b/src/app.ts",
  "@@ -1,4 +1,5 @@ export function main()",
  " const a = 1;",
  "-const b = 2;",
  "+const b = 3;",
  "+const c = 4;",
  " export { a, b };",
].join("\n");

const TWO_HUNK_PATCH = [
  "diff --git a/src/app.ts b/src/app.ts",
  "--- a/src/app.ts",
  "+++ b/src/app.ts",
  "@@ -1,2 +1,2 @@",
  "-const a = 1;",
  "+const a = 10;",
  " const stay = true;",
  "@@ -5,2 +5,2 @@",
  "-const z = 9;",
  "+const z = 90;",
  " export default z;",
].join("\n");

const baseWorktree: ExplorerWorktree = {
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
  dirty: { changed: 1, untracked: 0, conflicted: 0 },
  threads: [{ id: "t-1", title: "Session", running: false }],
};

const makeFile = (path: string, content = "const a = 1;\nconst b = 3;\nconst c = 4;\nexport { a, b };\n", overrides: Partial<FileContent> = {}): FileContent => ({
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

const makeDiff = (overrides: Partial<FileDiff> = {}): FileDiff => ({
  path: "src/app.ts",
  status: "modified",
  additions: 2,
  deletions: 1,
  patch: SAMPLE_PATCH,
  ...overrides,
});

let seq = 0;

beforeEach(() => {
  vi.resetAllMocks();
  vi.spyOn(sourceControlApi, "initProjectGit").mockImplementation(scmMocks.initProjectGit);
  vi.spyOn(sourceControlApi, "pullProject").mockImplementation(scmMocks.pullProject);
  vi.spyOn(sourceControlApi, "listBranches").mockImplementation(scmMocks.listBranches);
  vi.spyOn(sourceControlApi, "createBranch").mockImplementation(scmMocks.createBranch);
  vi.spyOn(sourceControlApi, "switchBranch").mockImplementation(scmMocks.switchBranch);
  vi.spyOn(sourceControlApi, "refreshVcsStatus").mockImplementation(scmMocks.refreshVcsStatus);
  vi.spyOn(sourceControlApi, "runGitAction").mockImplementation(scmMocks.runGitAction);
  vi.spyOn(sourceControlApi, "unstageHunk").mockImplementation(scmMocks.unstageHunk);

  useUi.setState({ diffLayout: "stacked", diffWrapLines: true });
  useWorkspace.setState({ projects: { data: [], loading: false, error: null }, threads: {} });
  apiMocks.tree.mockResolvedValue({ entries: [] });
  apiMocks.read.mockImplementation(async (path: string) => makeFile(path));
  apiMocks.save.mockImplementation(async ({ path, content }) => makeFile(path, content, { revision: "r2" }));
  apiMocks.diff.mockResolvedValue([]);
  apiMocks.stage.mockResolvedValue(undefined);
  apiMocks.fileAction.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  pruneProjectSessions(new Set());
});

describe("IDE-P10: DiffViewerPane (shared DiffPatch, line jump, stage-in-place, hunks, large guard)", () => {
  it("renders shared DiffPatch without raw-header miscoloring, toggles Unified/Split, and jumps to exact line on gutter click", async () => {
    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    const fileDiff = makeDiff();
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "worktree" ? [fileDiff] : []));
    session.store.setState({ tool: "Source Control" });

    const { container } = render(
      <Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />,
    );

    const rowBtn = await screen.findByTitle("src/app.ts");
    fireEvent.click(rowBtn);

    // Uses shared DiffPatch (.d2) instead of raw <pre class="code-patch">.
    expect(container.querySelector("pre.code-patch")).toBeNull();
    const patchEl = container.querySelector(".d2");
    expect(patchEl).not.toBeNull();
    expect(patchEl).toHaveAttribute("data-layout", "stacked");
    // Raw ---/+++ headers are never miscolored as del/add rows.
    expect(container.querySelectorAll(".d2 .l.del")).toHaveLength(1);
    expect(container.querySelectorAll(".d2 .l.add")).toHaveLength(2);
    expect(parseDiffLinesSafe("--- a/foo\n+++ b/foo\n+added\n").map((l) => l.kind)).toEqual(["meta", "meta", "add"]);

    // Toggle Split layout -> persisted in useUi and reflected in DiffPatch.
    fireEvent.click(screen.getByRole("radio", { name: "Split" }));
    expect(useUi.getState().diffLayout).toBe("split");
    expect(container.querySelector(".d2")).toHaveAttribute("data-layout", "split");

    // Click gutter line 3 ("const c = 4;") -> opens CodeEditor at exact line 3 (never opens chat comment form).
    const gutterLine3 = container.querySelector<HTMLButtonElement>('.d2 .gut[aria-label="Jump to line 3"]');
    expect(gutterLine3).not.toBeNull();
    fireEvent.click(gutterLine3!);

    const editor = await screen.findByRole("textbox", { name: "src/app.ts" });
    expect(editor).toHaveAttribute("data-jump-line", "3");
    expect(screen.queryByRole("textbox", { name: /Review comment/i })).toBeNull();
  });

  it("keeps DiffViewerPane open and refreshes scope/content in place when staging or unstaging (IDE-032)", async () => {
    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    let stagedList: FileDiff[] = [];
    let worktreeList: FileDiff[] = [makeDiff()];
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "staged" ? stagedList : worktreeList));
    apiMocks.stage.mockImplementation(async ({ staged }: { path: string; staged: boolean }) => {
      if (staged) {
        stagedList = [makeDiff()];
        worktreeList = [];
      } else {
        stagedList = [];
        worktreeList = [makeDiff()];
      }
    });
    session.store.setState({ tool: "Source Control" });

    render(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    fireEvent.click(await screen.findByTitle("src/app.ts"));

    // Stage from sidebar -> diff viewer stays open and flips to Unstage file!
    fireEvent.click(screen.getByRole("button", { name: "Stage src/app.ts" }));
    expect(await screen.findByRole("button", { name: "Unstage file" })).toBeVisible();
    expect(session.store.getState().diff?.path).toBe("src/app.ts");

    // Unstage directly from inline DiffViewerPane button -> viewer stays open and flips back to Stage file!
    fireEvent.click(screen.getByRole("button", { name: "Unstage file" }));
    expect(await screen.findByRole("button", { name: "Stage file" })).toBeVisible();
    expect(session.store.getState().diff?.path).toBe("src/app.ts");
  });

  it("unstages an individual hunk in Staged diff via /api/threads/{id}/diff/unstage without closing the viewer", async () => {
    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    let stagedList: FileDiff[] = [makeDiff({ patch: TWO_HUNK_PATCH })];
    let worktreeList: FileDiff[] = [];
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "staged" ? stagedList : worktreeList));
    scmMocks.unstageHunk.mockImplementation(async () => {
      stagedList = [makeDiff({ patch: SAMPLE_PATCH })];
      worktreeList = [makeDiff()];
    });
    session.store.setState({ tool: "Source Control" });

    render(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    fireEvent.click(await screen.findByTitle("src/app.ts"));

    const unstageHunkButtons = await screen.findAllByRole("button", { name: "Unstage hunk" });
    expect(unstageHunkButtons).toHaveLength(2);
    fireEvent.click(unstageHunkButtons[0]!);

    await waitFor(() => expect(scmMocks.unstageHunk).toHaveBeenCalledTimes(1));
    expect(scmMocks.unstageHunk).toHaveBeenCalledWith(
      "t-1",
      expect.objectContaining({
        path: "src/app.ts",
        patch: expect.stringContaining("-const a = 1;\n+const a = 10;"),
      }),
    );
    expect(session.store.getState().diff?.path).toBe("src/app.ts");
  });

  it("guards diffs over 512 KiB, disables hunk actions while truncated, and re-enables them after Load full diff", async () => {
    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    // Only the UTF-8 byte limit should trigger the preview.
    const additions = 512;
    const hugeBody = Array.from({ length: additions }, (_, i) => `+const line_${i} = "${"😀".repeat(256)}";`).join("\n");
    const hugePatch = `diff --git a/big.ts b/big.ts\n--- a/big.ts\n+++ b/big.ts\n@@ -1,1 +1,${additions} @@\n-const prev = 0;\n${hugeBody}\n`;
    expect(hugePatch.split("\n").length).toBeLessThan(LARGE_DIFF_LINES);
    expect(hugePatch.length).toBeLessThan(LARGE_DIFF_BYTES);
    expect(new TextEncoder().encode(hugePatch).byteLength).toBeGreaterThan(LARGE_DIFF_BYTES);

    const bigDiff = makeDiff({ path: "big.ts", status: "modified", additions, deletions: 1, patch: hugePatch });
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "staged" ? [bigDiff] : [bigDiff]));
    session.store.setState({ tool: "Source Control" });

    render(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    const rows = await screen.findAllByTitle("big.ts");
    // Open staged big diff: truncated preview must NOT expose Unstage hunk until full diff is loaded.
    fireEvent.click(rows[0]!);
    expect(screen.getByText(/Large diff/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Unstage hunk" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Revert hunk" })).toBeNull();

    // Open worktree big diff: truncated preview must NOT expose Revert hunk either.
    fireEvent.click(rows[1]!);
    expect(screen.queryByRole("button", { name: "Revert hunk" })).toBeNull();

    const loadBtn = screen.getByRole("button", { name: "Load full diff" });
    fireEvent.click(loadBtn);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Load full diff" })).toBeNull());
    expect(screen.getByRole("button", { name: "Revert hunk" })).toBeVisible();
  });
});

describe("IDE-P10: ConflictResolverPane (bounded side-by-side resolver, 32+ MB safety, IDE-051)", () => {
  it("computes bounded side-by-side diff instantaneously on a 32 MiB conflict without freezing", () => {
    const chunk = `${"const payload = '0123456789abcdef';\n".repeat(1000)}`; // ~36 KiB
    const hugeDraft = `// draft header\n${chunk.repeat(900)}`; // ~32 MiB
    const hugeDisk = `// disk header\n${chunk.repeat(900)}`;
    expect(hugeDraft.length).toBeGreaterThan(30 * 1024 * 1024);

    const start = performance.now();
    const result = computeConflictDiff(hugeDraft, hugeDisk);
    const elapsedMs = performance.now() - start;

    expect(result.truncated).toBe(true);
    expect(result.draftBytes).toBeGreaterThan(CONFLICT_PREVIEW_BYTES);
    expect(result.changedHunks).toBe(1);
    expect(result.rows[0]).toMatchObject({
      kind: "modified",
      draftText: "// draft header",
      diskText: "// disk header",
    });
    expect(elapsedMs).toBeLessThan(1000);
  });

  it("renders side-by-side draft vs disk actions, copies draft, reloads disk, and respects plain-browser read-only", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    vi.stubGlobal("__ORBYN_PREVIEWS__", false); // plain browser read-only

    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    await session.open("notes.ts", true);
    act(() => {
      session.update("notes.ts", {
        text: "line 1\nmy local draft\nline 3\n",
        conflict: makeFile("notes.ts", "line 1\non disk update\nline 3\n", { revision: "disk-rev" }),
        conflictKind: "changed_on_disk",
      });
    });

    render(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Compare files" }));

    const dialog = screen.getByRole("dialog", { name: "Compare notes.ts" });
    expect(within(dialog).getByText("Your unsaved draft")).toBeVisible();
    expect(within(dialog).getByText("On disk")).toBeVisible();
    expect(within(dialog).getByText("my local draft")).toBeVisible();
    expect(within(dialog).getByText("on disk update")).toBeVisible();

    // Plain browser disables overwriting disk but allows Copy my draft and Use disk version!
    expect(within(dialog).getByRole("button", { name: "Save my version" })).toBeDisabled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Copy my draft" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("line 1\nmy local draft\nline 3\n"));

    fireEvent.click(within(dialog).getByRole("button", { name: "Use disk version" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Compare notes.ts" })).toBeNull());
    expect(session.find("notes.ts")?.text).toBe("line 1\non disk update\nline 3\n");
    expect(session.find("notes.ts")?.conflict).toBeUndefined();
  });
  it("detects long-line differences past 4,000 chars and CRLF vs LF line-ending-only conflicts", async () => {
    const prefix = "a".repeat(4200);
    const longLineDiff = computeConflictDiff(`${prefix}_draft`, `${prefix}_disk`);
    expect(longLineDiff.changedHunks).toBe(1);
    expect(longLineDiff.modifiedLines).toBe(1);
    expect(longLineDiff.rows[0]?.differsBeyondClamp).toBe(true);

    const eolOnly = computeConflictDiff("one\r\ntwo\r\n", "one\ntwo\n");
    expect(eolOnly.lineEndingDiff).toEqual({ draftEol: "CRLF", diskEol: "LF", onlyDifference: true });

    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    await session.open("eol.ts", true);
    act(() => {
      session.update("eol.ts", {
        text: "one\r\ntwo\r\n",
        conflict: makeFile("eol.ts", "one\ntwo\n", { revision: "disk-eol" }),
        conflictKind: "changed_on_disk",
      });
    });
    render(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Compare files" }));
    expect(screen.getByText(/Only line endings differ \(Your draft: CRLF vs On disk: LF\)/)).toBeVisible();
  });

  it("never reports bogus EOL diff for a 2,005-line <200 KiB LF file differing only at line 2,001", async () => {
    const sharedPrefix = Array.from({ length: 2000 }, (_, i) => `const x${i} = ${i};`).join("\n");
    const draft = `${sharedPrefix}\nconst tail = "draft";\nconst a = 1;\nconst b = 2;\nconst c = 3;\nconst d = 4;\n`;
    const disk = `${sharedPrefix}\nconst tail = "disk";\nconst a = 1;\nconst b = 2;\nconst c = 3;\nconst d = 4;\n`;
    expect(draft.length).toBeLessThan(CONFLICT_PREVIEW_BYTES);

    const diff = computeConflictDiff(draft, disk);
    expect(diff.truncated).toBe(true);
    expect(diff.lineEndingDiff).toBeNull();
    expect(diff.differsBeyondPreview).toBe(true);

    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    await session.open("many-lines.ts", true);
    act(() => {
      session.update("many-lines.ts", {
        text: draft,
        conflict: makeFile("many-lines.ts", disk, { revision: "disk-2005" }),
        conflictKind: "changed_on_disk",
      });
    });
    render(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Compare files" }));
    expect(screen.getByText(/Changes begin after the preview window\./)).toBeVisible();
    expect(screen.queryByText(/EOL:/)).toBeNull();
  });
});

describe("IDE-P10: Native SourceControlTool (git init, branches, detached HEAD, sync, commit, discard)", () => {
  it("shows non-Git empty state and runs POST /api/projects/{id}/git/init", async () => {
    const projectId = `non-git-${++seq}`;
    const session = sessionFor({ projectId, worktreeId: "wt-main", revision: "rev" });
    const refreshCheckout = vi.fn();
    const updatedProject: Project = {
      id: projectId, name: "Plain", path: "/plain", trusted: true, is_git: true, created_at: "", managed: false, scratch: false,
    };
    scmMocks.initProjectGit.mockResolvedValueOnce(updatedProject);

    render(<Workbench session={session} row={baseWorktree} git={false} refreshed={0} refreshCheckout={refreshCheckout} />);
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));

    expect(screen.getByText("Not a Git repository")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Initialize Git repository" }));

    await waitFor(() => expect(scmMocks.initProjectGit).toHaveBeenCalledWith(projectId));
    expect(refreshCheckout).toHaveBeenCalledTimes(1);
  });

  it("shows Detached HEAD badge, switches & creates branches, and runs Fetch/Pull/Push/Commit with Cmd+Enter", async () => {
    const projectId = `scm-${++seq}`;
    const session = sessionFor({ projectId, worktreeId: "wt-main", revision: "rev" });
    const refreshCheckout = vi.fn();
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "worktree" ? [makeDiff()] : []));
    scmMocks.listBranches.mockResolvedValue([
      { name: "main", current: true, remote: false },
      { name: "feat/demo", current: false, remote: false },
    ]);
    scmMocks.switchBranch.mockResolvedValue(undefined);
    scmMocks.createBranch.mockResolvedValue(undefined);
    scmMocks.refreshVcsStatus.mockResolvedValue({
      branch: "main", detached: false, head: "abc1234", upstream: "origin/main", ahead: 1, behind: 0, changed: 1, untracked: 0, conflicted: 0,
    });
    scmMocks.pullProject.mockResolvedValue({ status: "pulled", branch: "main", upstream: "origin/main" });
    scmMocks.runGitAction.mockResolvedValue({ phases: [{ name: "commit", ok: true, message: null, url: null }], notice: null });

    session.store.setState({ tool: "Source Control" });
    const detachedRow: ExplorerWorktree = { ...baseWorktree, branch: null, detached: true, head: "deadbeef" };
    const { rerender } = render(
      <Workbench session={session} row={detachedRow} git refreshed={0} refreshCheckout={refreshCheckout} />,
    );
    expect(screen.getByText("Detached HEAD")).toBeVisible();
    expect(screen.getByRole("button", { name: "Commit" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Push" })).toBeDisabled();

    // Switch back to normal branch
    rerender(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={refreshCheckout} />);

    // Open branch popover, switch branch, and create a new branch
    fireEvent.click(screen.getByRole("button", { name: /main/i, expanded: false }));
    fireEvent.click(await screen.findByRole("button", { name: "feat/demo" }));
    await waitFor(() => expect(scmMocks.switchBranch).toHaveBeenCalledWith("t-1", "feat/demo", undefined));

    fireEvent.click(screen.getByRole("button", { name: /main/i, expanded: false }));
    const newBranchInput = await screen.findByLabelText("New branch name");
    fireEvent.change(newBranchInput, { target: { value: "feat/new" } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => expect(scmMocks.createBranch).toHaveBeenCalledWith("t-1", "feat/new", undefined));

    // Fetch status, Pull, Push
    fireEvent.click(screen.getByRole("button", { name: "Fetch status" }));
    expect(await screen.findByText(/1 ahead, 0 behind origin\/main/)).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Pull" }));
    expect(await screen.findByText(/Pulled origin\/main into main/)).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Push" }));
    await waitFor(() => expect(scmMocks.runGitAction).toHaveBeenCalledWith("t-1", { push: true }));

    // Commit via Ctrl+Enter in commit composer
    const textarea = screen.getByLabelText("Commit message");
    fireEvent.change(textarea, { target: { value: "feat: polish source control" } });
    fireEvent.keyDown(textarea, { key: "Enter", ctrlKey: true });
    await waitFor(() =>
      expect(scmMocks.runGitAction).toHaveBeenCalledWith("t-1", { commit_message: "feat: polish source control", push: false }),
    );
    expect(textarea).toHaveValue("");
  });

  it("supports Stage All / Unstage All, explicit Discard confirmation dialog, and live explorer refresh", async () => {
    const projectId = `scm-${++seq}`;
    const session = sessionFor({ projectId, worktreeId: "wt-main", revision: "rev" });
    const tracked = makeDiff({ path: "src/app.ts", status: "modified" });
    const untracked = makeDiff({ path: "src/new.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+hello\n" });

    let staged: FileDiff[] = [];
    let worktree: FileDiff[] = [tracked, untracked];
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "staged" ? staged : worktree));
    apiMocks.stage.mockImplementation(async ({ path, staged: toStage }: { path: string; staged: boolean }) => {
      if (toStage) {
        const hit = worktree.find((f) => f.path === path);
        if (hit) {
          worktree = worktree.filter((f) => f.path !== path);
          staged = [...staged, hit];
        }
      } else {
        const hit = staged.find((f) => f.path === path);
        if (hit) {
          staged = staged.filter((f) => f.path !== path);
          worktree = [...worktree, hit];
        }
      }
    });

    session.store.setState({ tool: "Source Control" });
    render(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);

    // Stage All stages both files sequentially
    fireEvent.click(await screen.findByRole("button", { name: "Stage all changes" }));
    await waitFor(() => expect(apiMocks.stage).toHaveBeenCalledTimes(2));
    expect(await screen.findByRole("button", { name: "Unstage all changes" })).toBeVisible();

    // Unstage All moves both back to Changes
    fireEvent.click(screen.getByRole("button", { name: "Unstage all changes" }));
    expect(await screen.findByRole("button", { name: "Stage all changes" })).toBeVisible();

    // Discard requires explicit confirmation dialog before mutating disk!
    fireEvent.click(screen.getByRole("button", { name: "Discard src/new.ts" }));
    const confirmDialog = screen.getByRole("dialog", { name: "Discard changes?" });
    expect(apiMocks.fileAction).not.toHaveBeenCalled();
    fireEvent.click(within(confirmDialog).getByRole("button", { name: "Delete file" }));
    await waitFor(() => expect(apiMocks.fileAction).toHaveBeenCalledWith({ action: "delete", path: "src/new.ts" }));

    // Discard tracked modified file reverts working-tree hunks via revision-checked save!
    apiMocks.read.mockResolvedValueOnce(makeFile("src/app.ts", "const a = 1;\nconst b = 3;\nconst c = 4;\nexport { a, b };\n", { revision: "disk-r1" }));
    fireEvent.click(screen.getByRole("button", { name: "Discard src/app.ts" }));
    const trackedDialog = screen.getByRole("dialog", { name: "Discard changes?" });
    fireEvent.click(within(trackedDialog).getByRole("button", { name: "Discard changes" }));
    await waitFor(() =>
      expect(apiMocks.save).toHaveBeenCalledWith({
        path: "src/app.ts",
        content: "const a = 1;\nconst b = 2;\nexport { a, b };\n",
        base_revision: "disk-r1",
      }),
    );

    // Live explorer invalidation reloads diffs automatically.
    const stopRefresh = startDataRefresh();
    try {
      const callsBefore = apiMocks.diff.mock.calls.length;
      act(() => { dataChanged(`explorer:${projectId}`); });
      await waitFor(() => expect(apiMocks.diff.mock.calls.length).toBeGreaterThan(callsBefore));
    } finally {
      stopRefresh();
    }
  });

  it("handles missing session honestly and preserves commit draft when a git phase fails", async () => {
    const session = sessionFor({ projectId: `scm-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "worktree" ? [makeDiff()] : []));
    session.store.setState({ tool: "Source Control" });

    const noThreadRow: ExplorerWorktree = { ...baseWorktree, threads: [] };
    const { rerender } = render(
      <Workbench session={session} row={noThreadRow} git refreshed={0} refreshCheckout={vi.fn()} />,
    );
    expect(await screen.findByText(/Start a session in this checkout to commit/i)).toBeVisible();
    expect(screen.getByRole("button", { name: "Commit" })).toBeDisabled();
    expect(scmMocks.runGitAction).not.toHaveBeenCalled();

    // With a session attached, a failing commit phase surfaces the exact error and keeps the message intact.
    scmMocks.runGitAction.mockResolvedValueOnce({
      phases: [{ name: "commit", ok: false, message: "Pre-commit hook rejected lint", url: null }],
      notice: null,
    });
    rerender(<Workbench session={session} row={baseWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    const textarea = screen.getByLabelText("Commit message");
    fireEvent.change(textarea, { target: { value: "fix: keep me" } });
    fireEvent.click(screen.getByRole("button", { name: "Commit" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Pre-commit hook rejected lint");
    expect(textarea).toHaveValue("fix: keep me");
  });

  it("hides SCM badges on hover/focus with opaque row-action backing and keeps labels >= 11px without resize grip", () => {
    const css = readFileSync(resolve(process.cwd(), "src/features/ide/tools/sourceControl/sourceControl.css"), "utf8");
    expect(css).not.toContain("--text-micro");
    expect(css).toMatch(/\.ide-scm-commit-input\s*\{[^}]*resize:\s*none;/s);
    expect(css).toMatch(/\.ide-scm-file-item:hover\s*\{\s*background:\s*var\(--color-rowHover\);/);
    expect(css).toMatch(/\.ide-scm-file-item:hover > \.ide-scm-file-row:hover,\s*\.ide-scm-file-item\[data-current="true"\] > \.ide-scm-file-row:hover\s*\{\s*background:\s*transparent;/s);
    expect(css).toMatch(/\.ide-scm-file-item:hover \.ide-scm-badge,\s*\.ide-scm-file-item:focus-within \.ide-scm-badge\s*\{\s*opacity:\s*0;/s);
    expect(css).toMatch(/linear-gradient\(var\(--color-rowHover\), var\(--color-rowHover\)\), var\(--color-sidebar\)/);
    expect(css).toMatch(/linear-gradient\(var\(--color-selected\), var\(--color-selected\)\), var\(--color-sidebar\)/);
    expect(css).toMatch(/html\.window-translucent \.ide-scm-file-item:hover \.ide-scm-row-actions[\s\S]*?var\(--surface-vibrancy\)/);
    expect(css).toMatch(/@media \(pointer: coarse\)[\s\S]*?\.ide-scm-file-item:hover \.ide-scm-badge[\s\S]*?opacity:\s*1;/);
  });
});
