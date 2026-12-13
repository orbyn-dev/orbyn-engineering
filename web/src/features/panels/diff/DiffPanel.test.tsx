import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { FileDiff } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { fileTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import type { DiffBookmark } from "./diffBookmark";
import * as panelsApi from "../api";
import * as editorModule from "../files/openInEditor";
import { DiffPanel } from "./DiffPanel";

const GIT_HEADER = "diff --git a/auth/redirect.ts b/auth/redirect.ts\nindex 1111111..2222222 100644\n--- a/auth/redirect.ts\n+++ b/auth/redirect.ts\n";
const HUNK = "@@ -14,3 +14,4 @@ after(req)\n export function after(req) {\n-  return \"/home\"\n+  const next = req.query.next\n+  return inside(next) ? next : \"/\"\n }\n";
const REDIRECT: FileDiff = { path: "auth/redirect.ts", status: "modified", additions: 2, deletions: 1, patch: GIT_HEADER + HUNK };
const TEST: FileDiff = { path: "auth/redirect.test.ts", status: "modified", additions: 2, deletions: 2, patch: "@@ -1,2 +1,2 @@\n-old test\n+new test\n same\n" };
const BRANCHES = [
  { name: "main", current: false, remote: false },
  { name: "develop", current: false, remote: false },
  { name: "fix/login", current: true, remote: false },
];

/** A panel as the service would fill it: one checkout in Git, nothing linked, no Jujutsu. */
function setup(files: FileDiff[] | (() => Promise<FileDiff[]>) = [REDIRECT, TEST], options: { width?: number; active?: boolean } = {}) {
  const diff = vi.spyOn(api, "diff").mockImplementation(async () => (typeof files === "function" ? files() : files));
  vi.spyOn(api, "checkpoints").mockResolvedValue([]);
  vi.spyOn(api, "commits").mockResolvedValue([]);
  vi.spyOn(api, "jjStatus").mockResolvedValue(null);
  vi.spyOn(api, "branches").mockResolvedValue(BRANCHES);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  if (options.width) {
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const width = this.classList.contains("x2-pbody") ? options.width! : 0;
      return { width, height: 0, top: 0, left: 0, right: width, bottom: 0, x: 0, y: 0, toJSON: () => ({}) };
    });
  }
  return diff;
}

const rowsOf = () => [...screen.getByRole("group", { name: "Changed files" }).querySelectorAll<HTMLElement>("button.fli")];

const open = async () => {
  render(<DiffPanel threadId="t" />);
  await screen.findByRole("button", { name: "Scope: Working tree" });
};

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
});
afterEach(() => {
  vi.restoreAllMocks();
  useComposerChips.setState({ chips: {}, sent: {} });
});

// changes-default
it("changes-default: draws one header, a file list with change letters and the first file's lines with their own numbers, without the raw git header", async () => {
  setup();
  await open();
  expect(screen.getByRole("button", { name: "Scope: Working tree" })).toHaveAttribute("aria-haspopup", "menu");
  expect(screen.getByText(/^\+4/)).toBeInTheDocument();
  const list = screen.getByRole("group", { name: "Changed files" });
  expect(rowsOf().map((row) => row.textContent)).toEqual(["Mauth/redirect.ts+2 −1", "Mauth/redirect.test.ts+2 −2"]);
  expect(within(list).getByRole("button", { name: /^Modified auth\/redirect\.ts/ })).toHaveAttribute("aria-current", "true");
  const patch = screen.getByRole("group", { name: "Patch" });
  expect(patch).toHaveTextContent("@@ after(req)");
  expect(patch).not.toHaveTextContent("diff --git");
  expect(patch).not.toHaveTextContent("index 1111111");
  expect(patch).not.toHaveTextContent("+++ b/");
  // The removed line is numbered on the old side, the added ones on the new side.
  expect(within(patch).getByRole("button", { name: "Comment on line 15" })).toBeInTheDocument();
  expect(within(patch).getByRole("button", { name: "Comment on line 16" })).toBeInTheDocument();
  expect(within(patch).queryByRole("button", { name: "Comment on line 17" })).toBeInTheDocument();
});

it("picking a file in the list shows that file, and the list filter narrows the rows", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ }));
  expect(screen.getByRole("group", { name: "Patch" })).toHaveTextContent("new test");
  await user.type(screen.getByRole("searchbox", { name: "Filter files" }), "REDIRECT.TS");
  expect(rowsOf()).toHaveLength(1);
});

it("panel-workflow-changes: restores the selected file and scroll position after leaving the tab", async () => {
  setup();
  const bookmark: { current: DiffBookmark | null } = { current: null };
  const view = render(<DiffPanel threadId="t" bookmark={bookmark} />);
  await userEvent.setup().click(await screen.findByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ }));
  const patch = screen.getByRole("group", { name: "Patch" }).closest<HTMLElement>(".x2main")!;
  patch.scrollTop = 275;
  fireEvent.scroll(patch);
  expect(bookmark.current?.top).toBe(275);
  // Switch before the browser dispatches the next frame's scroll events.
  patch.scrollTop = 515;
  const list = view.container.querySelector<HTMLElement>(".fl2")!;
  list.scrollTop = 38;
  view.unmount();

  render(<DiffPanel threadId="t" bookmark={bookmark} />);
  const restored = await screen.findByRole("group", { name: "Patch" });
  expect(restored).toHaveTextContent("new test");
  expect(restored.closest(".x2main")?.scrollTop).toBe(515);
  expect(document.querySelector(".fl2")?.scrollTop).toBe(38);
});

it("the arrow keys move between rows of the file list", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  screen.getByRole("button", { name: /^Modified auth\/redirect\.ts/ }).focus();
  await user.keyboard("{ArrowDown}");
  expect(screen.getByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ })).toHaveFocus();
  await user.keyboard("{ArrowUp}");
  expect(screen.getByRole("button", { name: /^Modified auth\/redirect\.ts/ })).toHaveFocus();
});

// scope menu, turn and commit pickers, jj
it("changes-scope-menu: the scope menu names the six scopes and a pick reads that scope", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  const menu = await screen.findByRole("menu", { name: "Scope" });
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Working tree", "Staged", "Turn", "Thread", "Branch", "Commit"]);
  await user.click(within(menu).getByRole("menuitem", { name: "Branch" }));
  expect(screen.getByRole("button", { name: "Scope: Branch" })).toBeInTheDocument();
  expect(screen.queryByRole("menu", { name: "Turn" })).toBeNull();
});

// changes-turn-picker
it("changes-turn-picker: choosing Turn opens the drawn turn list: newest first, the current one checked, with time, totals and files; a pick changes the scope in place", async () => {
  const user = userEvent.setup();
  const diff = setup();
  vi.spyOn(api, "checkpoints").mockResolvedValue([
    { run_id: "r1", start: "s1", end: "e1", created_at: "2026-11-12T14:12:00" },
    { run_id: "r2", start: "s2", end: "e2", created_at: "2026-11-12T14:31:00" },
  ]);
  await open();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Turn" }));
  const picker = await screen.findByRole("menu", { name: "Turn" });
  expect(within(picker).getByText("Turns in this thread")).toBeInTheDocument();
  expect(screen.queryByRole("combobox")).toBeNull();
  const rows = within(picker).getAllByRole("menuitem");
  expect(rows.map((row) => row.getAttribute("data-label"))).toEqual(["Turn 2", "Turn 1"]);
  expect(rows[0]).toHaveAttribute("aria-current", "true");
  expect(rows[1]).not.toHaveAttribute("aria-current");
  await waitFor(() => expect(rows[0]).toHaveTextContent("14:31 · +4 −3 · 2 files"));
  expect(screen.getByRole("button", { name: "Compare turn 1 to turn 2" })).toBeInTheDocument();
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), "turn&run=r2"));
  await user.click(within(picker).getByRole("menuitem", { name: /^Turn 1/ }));
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), "turn&run=r1"));
  expect(screen.queryByRole("menu", { name: "Turn" })).toBeNull();
  expect(screen.getByRole("button", { name: "Scope: Turn" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Compare start to turn 1" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Restore files to before this response" })).toBeInTheDocument();
  // The pair opens the list again.
  await user.click(screen.getByRole("button", { name: "Compare start to turn 1" }));
  expect(await screen.findByRole("menu", { name: "Turn" })).toBeInTheDocument();
});

// changes-commit-picker
it("changes-commit-picker: choosing Commit opens the drawn commit list with hash, subject, author and time; a pick changes the scope in place", async () => {
  const user = userEvent.setup();
  const diff = setup();
  vi.spyOn(api, "commits").mockResolvedValue([
    { sha: "a3f9c21".padEnd(40, "0"), author: "Jo Smith", date: new Date().toISOString(), subject: "Use next for the redirect" },
    { sha: "7be0d44".padEnd(40, "0"), author: "Mia Kay", date: new Date(Date.now() - 86_400_000 * 20).toISOString(), subject: "Add tests for inside()" },
  ]);
  await open();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Commit" }));
  const picker = await screen.findByRole("menu", { name: "Commit" });
  expect(within(picker).getByText("Commits on fix/login")).toBeInTheDocument();
  expect(screen.queryByRole("combobox")).toBeNull();
  const rows = within(picker).getAllByRole("menuitem");
  expect(rows).toHaveLength(2);
  expect(rows[0]).toHaveAttribute("aria-current", "true");
  expect(rows[0]).toHaveTextContent("a3f9c21Use next for the redirectJS");
  expect(rows[1]).toHaveTextContent("7be0d44Add tests for inside()MK");
  expect(screen.getByRole("button", { name: "Compare a3f9c21^ to a3f9c21" })).toBeInTheDocument();
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), `commit&sha=${"a3f9c21".padEnd(40, "0")}`));
  await user.click(rows[1]!);
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), `commit&sha=${"7be0d44".padEnd(40, "0")}`));
  expect(screen.queryByRole("menu", { name: "Commit" })).toBeNull();
  expect(screen.getByRole("button", { name: "Compare 7be0d44^ to 7be0d44" })).toBeInTheDocument();
});

it("the Commit scope lists the commits, and a commit's comments show only on that commit", async () => {
  const user = userEvent.setup();
  setup();
  vi.spyOn(api, "commits").mockResolvedValue([{ sha: "a".repeat(40), author: "", date: "", subject: "First" }]);
  useComposerChips.getState().add("t", { id: "c", kind: "review", path: "auth/redirect.ts", line: 16, comment: "Here", excerpt: "x", sourceRevision: "diff:worktree", sourceCwd: "/repo" });
  await open();
  expect(await screen.findByRole("note", { name: "Review comment auth/redirect.ts:16" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Commit" }));
  await screen.findByRole("menu", { name: "Commit" });
  await waitFor(() => expect(screen.queryByRole("note", { name: "Review comment auth/redirect.ts:16" })).toBeNull());
});

it("shows a Jujutsu checkout's change above the header", async () => {
  setup();
  vi.spyOn(api, "jjStatus").mockResolvedValue({ change_id: "kkmpptxz", commit_id: "a1b2c3", bookmarks: ["main"], description: "Fix it", conflict: false } as never);
  await open();
  expect(await screen.findByRole("note", { name: "Jujutsu change" })).toHaveTextContent("kkmpptxz");
});

// changes-view-menu
it("changes-view-menu: View options holds Unified, Split, whitespace, test files, collapse and wrap, and is lit when one differs from the default", async () => {
  const user = userEvent.setup();
  setup(undefined, { width: 800 });
  await open();
  const button = screen.getByRole("button", { name: "View options" });
  expect(button).not.toHaveClass("on");
  await user.click(button);
  const menu = await screen.findByRole("menu", { name: "View options" });
  expect([...menu.querySelectorAll("[role^=menuitem]")].map((item) => item.textContent)).toEqual([
    "Unified", "Split", "Ignore whitespace", "Hide test files", "Collapse all files", "Wrap long lines",
  ]);
  expect(within(menu).getByRole("menuitemradio", { name: "Unified" })).toBeChecked();
  expect(within(menu).getByRole("menuitemcheckbox", { name: "Wrap long lines" })).toBeChecked();
  await user.click(within(menu).getByRole("menuitemcheckbox", { name: "Ignore whitespace" }));
  expect(useUi.getState().diffIgnoreWhitespace).toBe(true);
  expect(screen.getByRole("button", { name: "View options" })).toHaveClass("on");
  await user.click(within(screen.getByRole("menu", { name: "View options" })).getByRole("menuitemcheckbox", { name: "Wrap long lines" }));
  expect(useUi.getState().diffWrapLines).toBe(false);
  expect(screen.getByRole("group", { name: "Patch" })).toHaveAttribute("data-wrap", "off");
});

it("Hide test files drops test files, and Collapse all files leaves nothing open until a file is picked", async () => {
  const user = userEvent.setup();
  setup();
  useUi.getState().setPrefs({ diffHideTests: true });
  await open();
  expect(screen.queryByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ })).toBeNull();
  useUi.getState().setPrefs({ diffHideTests: false, diffFilesCollapsed: true });
  await waitFor(() => expect(screen.queryByRole("group", { name: "Patch" })).toBeNull());
  expect(rowsOf()).toHaveLength(2);
  await user.click(screen.getByRole("button", { name: /^Modified auth\/redirect\.ts/ }));
  expect(screen.getByRole("group", { name: "Patch" })).toBeInTheDocument();
});

it("Ignore whitespace drops pairs that differ only in spacing", async () => {
  setup([{ path: "s.txt", status: "modified", additions: 1, deletions: 1, patch: "@@ -1 +1 @@\n-a  b\n+a b\n" }]);
  useUi.getState().setPrefs({ diffIgnoreWhitespace: true });
  await open();
  expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll(".l.add, .l.del")).toHaveLength(0);
});

// changes-compare-menu
it("changes-compare-menu: the pair is the base and the branch, and its menu picks the base of the Branch scope", async () => {
  const user = userEvent.setup();
  const diff = setup();
  await open();
  const pair = await screen.findByRole("button", { name: "Compare main to fix/login" });
  // The Working tree takes no base, so the pair is context only.
  expect(pair).toHaveAttribute("aria-disabled", "true");
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Branch" }));
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), "branch&base=main"));
  await user.click(screen.getByRole("button", { name: "Compare main to fix/login" }));
  const menu = await screen.findByRole("menu", { name: "Compare" });
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["main", "develop", "fix/loginthis branch"]);
  expect([...menu.querySelectorAll(".menu-heading")].map((heading) => heading.textContent)).toEqual(["Base", "Compare with"]);
  expect(within(menu).getByRole("menuitem", { name: /^main/ })).toHaveAttribute("aria-current", "true");
  await user.click(within(menu).getByRole("menuitem", { name: "develop" }));
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), "branch&base=develop"));
  expect(screen.getByRole("button", { name: "Compare develop to fix/login" })).toBeInTheDocument();
});

// changes-empty
it("changes-empty: an empty Working tree says so in one line and offers the Branch scope", async () => {
  const user = userEvent.setup();
  const diff = setup([]);
  await open();
  expect(await screen.findByText("No changes in Working tree.")).toBeInTheDocument();
  expect(screen.getByText("Everything is committed.")).toBeInTheDocument();
  expect(screen.getByText(/^\+0/)).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Show Branch changes" }));
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), "branch&base=main"));
  expect(screen.getByRole("button", { name: "Scope: Branch" })).toBeInTheDocument();
});

// changes-error
it("changes-error: a failed read keeps the header, shows one error row with the reason in its tooltip and no old diff, and Try again reads again", async () => {
  const user = userEvent.setup();
  let fail = false;
  const diff = setup(async () => {
    if (fail) throw new ApiFailure("git_failed", "fatal: bad object", 500);
    return [REDIRECT];
  });
  await open();
  await screen.findByRole("group", { name: "Patch" });
  fail = true;
  await user.click(screen.getByRole("button", { name: "Refresh" }));
  const row = await screen.findByRole("alert");
  expect(row).toHaveTextContent("Couldn’t read the changes.");
  expect(row).toHaveAttribute("title", "fatal: bad object");
  expect(screen.getByRole("button", { name: "Scope: Working tree" })).toBeInTheDocument();
  expect(screen.queryByRole("group", { name: "Patch" })).toBeNull();
  fail = false;
  await user.click(within(row).getByRole("button", { name: "Try again" }));
  await screen.findByRole("group", { name: "Patch" });
  expect(diff.mock.calls.length).toBeGreaterThanOrEqual(3);
});

it("shows a quiet Untrusted folder state without a red error banner or Try again when diff fails with folder_untrusted", async () => {
  setup(async () => {
    throw new ApiFailure("folder_untrusted", "Trust this folder before running an engine in it.", 403);
  });
  await open();
  expect(await screen.findByText("Untrusted folder")).toBeInTheDocument();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(document.querySelector(".x2banner.err")).toBeNull();
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  expect(screen.queryByText(/Couldn[’']t read the changes/)).toBeNull();
});

// changes-loading
it("changes-loading: the header is usable at once and placeholder rows come only after 400 ms", async () => {
  setup(() => new Promise<FileDiff[]>(() => undefined));
  await open();
  expect(screen.getByRole("status")).toHaveTextContent("Loading changes");
  expect(document.querySelectorAll(".x2sk")).toHaveLength(0);
  expect(screen.getByRole("button", { name: "View options" })).toBeEnabled();
  await waitFor(() => expect(document.querySelectorAll(".x2sk")).toHaveLength(7), { timeout: 2000 });
});

// changes-binary
it("changes-binary: a binary file says it changed, with Open, and no sizes are made up", async () => {
  const user = userEvent.setup();
  setup([{ path: "assets/logo.png", status: "modified", additions: 0, deletions: 0, patch: "diff --git a/assets/logo.png b/assets/logo.png\nindex 1..2 100644\nBinary files a/assets/logo.png and b/assets/logo.png differ\n" }]);
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "assets/logo.png", repository_path: "assets/logo.png" });
  await open();
  expect(await screen.findByText("Binary file changed.")).toBeInTheDocument();
  expect(screen.queryByRole("group", { name: "Patch" })).toBeNull();
  expect(screen.getByText(/^\+0/)).toBeInTheDocument();
  await user.click(screen.getAllByRole("button", { name: "Open" }).at(-1)!);
  await waitFor(() => expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "thread", path: "assets/logo.png" })));
});

// changes-rename
it("changes-rename: a rename names the new and the old path with its similarity, and a pure rename says there are no line changes", async () => {
  setup([
    { path: "auth/next.ts", status: "renamed", additions: 1, deletions: 1, patch: "diff --git a/auth/redirect.ts b/auth/next.ts\nsimilarity index 94%\nrename from auth/redirect.ts\nrename to auth/next.ts\nindex 1..2 100644\n--- a/auth/redirect.ts\n+++ b/auth/next.ts\n@@ -1 +1 @@\n-a\n+b\n" },
    { path: "docs/b.md", status: "renamed", additions: 0, deletions: 0, patch: "diff --git a/a.md b/docs/b.md\nsimilarity index 100%\nrename from a.md\nrename to docs/b.md\n" },
  ]);
  const user = userEvent.setup();
  await open();
  const rows = rowsOf();
  expect(rows[0]).toHaveTextContent("Rauth/next.ts ← auth/redirect.ts94%");
  await user.click(rows[1]!);
  expect(screen.getByText("Renamed, no changes to the lines")).toBeInTheDocument();
});

// changes-conflict
it("changes-conflict: a conflict is listed first with a !, counted in the header and sent to the editor from one banner", async () => {
  const user = userEvent.setup();
  setup([REDIRECT, { path: "auth/session.ts", status: "conflicted", additions: 0, deletions: 0, patch: "@@ -1,3 +1,3 @@\n <<<<<<< HEAD\n+  return \"/\"\n=======\n-  return \"/home\"\n>>>>>>> main\n" }]);
  const opened = vi.spyOn(api, "openInEditor").mockResolvedValue(undefined);
  vi.spyOn(api, "editors").mockResolvedValue([{ id: "code", name: "VS Code", launchable: true } as never]);
  await open();
  expect(await screen.findByText("1 conflict")).toBeInTheDocument();
  const rows = rowsOf();
  expect(rows[0]).toHaveTextContent("!auth/session.tsconflict");
  expect(within(rows[0]!).getByLabelText("Conflicted")).toHaveClass("xg-bang");
  expect(screen.getByText(/Merge conflict in 1 file\. Resolve them in the editor, then refresh\./)).toBeInTheDocument();
  await user.click(screen.getAllByRole("button", { name: "Open in editor" })[0]!);
  await waitFor(() => expect(opened).toHaveBeenCalledWith("t", expect.objectContaining({ path: "." })));
});

// changes-huge
it("changes-huge: a lock file starts collapsed behind one row, and Show anyway draws its lines", async () => {
  const user = userEvent.setup();
  const body = Array.from({ length: 400 }, (_, at) => `+line ${at}`).join("\n");
  setup([{ path: "package-lock.json", status: "modified", additions: 400, deletions: 0, patch: `@@ -0,0 +1,400 @@\n${body}\n` }]);
  await open();
  expect(await screen.findByText("Large diff: 400 lines not shown.")).toBeInTheDocument();
  expect(screen.getAllByText(/^\+400/).length).toBeGreaterThan(0);
  expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll(".l")).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Show anyway" }));
  expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll(".l")).toHaveLength(400);
  expect(screen.queryByText(/Large diff/)).toBeNull();
});

it("a diff over 2,000 lines is cut after its first screen and says how much is hidden", async () => {
  const body = Array.from({ length: 2500 }, (_, at) => `+line ${at}`).join("\n");
  setup([{ path: "src/big.ts", status: "added", additions: 2500, deletions: 0, patch: `@@ -0,0 +1,2500 @@\n${body}\n` }]);
  await open();
  expect(await screen.findByText("Large diff: 501 lines not shown.")).toBeInTheDocument();
}, 20_000);

// changes-find
it("changes-find: ⌘F opens the find bar, which counts matches across all files, steps with the arrows and closes with Esc", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  expect(screen.queryByRole("searchbox", { name: "Find in diff" })).toBeNull();
  screen.getByRole("group", { name: "Patch" }).focus();
  await user.keyboard("{Meta>}f{/Meta}");
  const input = await screen.findByRole("searchbox", { name: "Find in diff" });
  await user.type(input, "next");
  // Four in the first file, none in the other; a test file match is counted too.
  expect(await screen.findByText("1 of 4")).toBeInTheDocument();
  expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll("mark.fhit")).toHaveLength(4);
  await user.keyboard("{ArrowDown}");
  expect(screen.getByText("2 of 4")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Previous match" }));
  expect(screen.getByText("1 of 4")).toBeInTheDocument();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("searchbox", { name: "Find in diff" })).toBeNull();
  expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll("mark.fhit")).toHaveLength(0);
});

it("a match in another file opens that file", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  screen.getByRole("group", { name: "Patch" }).focus();
  await user.keyboard("{Control>}f{/Control}");
  await user.type(await screen.findByRole("searchbox", { name: "Find in diff" }), "new test");
  expect(await screen.findByText("1 of 1")).toBeInTheDocument();
  await waitFor(() => expect(screen.getByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ })).toHaveAttribute("aria-current", "true"));
});

// changes-markdown-rendered
it("changes-markdown-rendered: a Markdown file offers Rendered and Source, remembered, and says comments are off while rendered", async () => {
  const user = userEvent.setup();
  setup([{ path: "docs/login.md", status: "modified", additions: 1, deletions: 0, patch: "@@ -1 +1,2 @@\n # Login\n+Sign in.\n" }]);
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "docs/login.md", repository_path: "docs/login.md" });
  const read = vi.spyOn(await import("../api"), "readThreadFile").mockResolvedValue({ content: "# Login\n\nSign in.\n", binary: false, truncated: false, size: 3, revision: "r" } as never);
  await open();
  const toggle = screen.getByRole("radiogroup", { name: "View" });
  expect(within(toggle).getByRole("radio", { name: "Source" })).toBeChecked();
  await user.click(within(toggle).getByRole("radio", { name: "Rendered" }));
  expect(useUi.getState().diffMarkdownRendered).toBe(true);
  expect(await screen.findByRole("heading", { name: "Login" })).toBeInTheDocument();
  expect(screen.queryByRole("group", { name: "Patch" })).toBeNull();
  expect(screen.getByRole("radiogroup", { name: "View" })).toHaveAttribute("title", "Switch to Source to comment on lines");
  expect(read).toHaveBeenCalled();
});

it("a Markdown file of a Commit scope has no Rendered, since the checkout is not that commit", async () => {
  const user = userEvent.setup();
  setup([{ path: "docs/login.md", status: "modified", additions: 1, deletions: 0, patch: "@@ -1 +1,2 @@\n # Login\n+Sign in.\n" }]);
  vi.spyOn(api, "commits").mockResolvedValue([{ sha: "a".repeat(40), author: "", date: "", subject: "First" }]);
  await open();
  expect(screen.getByRole("radiogroup", { name: "View" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Commit" }));
  await screen.findByRole("menu", { name: "Commit" });
  await waitFor(() => expect(screen.queryByRole("radiogroup", { name: "View" })).toBeNull());
});

it("changes-narrow: below 640 px the pair sits on its own row under the list and the patch stacks", async () => {
  setup(undefined, { width: 380 });
  useUi.getState().setPrefs({ diffLayout: "split" });
  await open();
  expect(document.querySelectorAll(".ch2 > .chrow")).toHaveLength(2);
  expect(document.querySelector(".x2cols")).toBeNull();
  expect(screen.getByRole("group", { name: "Patch" })).toHaveAttribute("data-layout", "stacked");
});

it("changes-split: below 640 px Split is off, with its reason", async () => {
  const user = userEvent.setup();
  setup(undefined, { width: 380 });
  useUi.getState().setPrefs({ diffLayout: "split" });
  await open();
  await user.click(screen.getByRole("button", { name: "View options" }));
  const split = await screen.findByRole("menuitemradio", { name: "Split" });
  expect(split).toBeDisabled();
  expect(split).toHaveAttribute("title", "Needs about 640 px");
});

it("changes-wide: from 640 px the pair joins the first row and the file list moves beside the diff", async () => {
  setup(undefined, { width: 900 });
  await open();
  expect(document.querySelectorAll(".ch2 > .chrow")).toHaveLength(1);
  expect(document.querySelector(".x2cols > .fl2")).not.toBeNull();
  expect(document.querySelector(".x2cols > .x2main")).not.toBeNull();
});

it("Split puts the old side on the left and the new side on the right, each with its own numbers", async () => {
  setup(undefined, { width: 900 });
  useUi.getState().setPrefs({ diffLayout: "split" });
  await open();
  const patch = screen.getByRole("group", { name: "Patch" });
  expect(patch).toHaveAttribute("data-layout", "split");
  const pairs = patch.querySelectorAll(".sp2");
  expect(pairs).toHaveLength(4);
  // The pair of the changed line: the old 15 on the left, the new 15 on the right.
  const changed = pairs[1]!;
  expect(changed.querySelector(".l.del")).toHaveTextContent("15");
  expect(changed.querySelector(".l.add")).toHaveTextContent("15");
  expect(within(changed as HTMLElement).getAllByRole("button", { name: "Comment on line 15" })).toHaveLength(1);
});

// comment-hover, comment-select, comment-thread
it("comment-select: a line's number is the button that starts a comment; shift selects a range and the box opens under the last line", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Comment on line 15" }));
  await user.keyboard("{Shift>}");
  await user.click(screen.getByRole("button", { name: "Comment on line 16" }));
  await user.keyboard("{/Shift}");
  expect(screen.getByRole("toolbar", { name: "Selection" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Comment" }));
  const box = screen.getByRole("textbox", { name: "Review comment on auth/redirect.ts line 15–16" });
  expect(screen.getByText("Comment on lines 15–16")).toBeInTheDocument();
  expect(screen.getByText("Sent with your next message")).toBeInTheDocument();
  expect(box.closest("form")?.previousElementSibling).toHaveTextContent("inside(next)");
  expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll(".l.lsel")).toHaveLength(2);
});

it("comment-select: dragging down the gutter selects the lines it passes over", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  const patch = screen.getByRole("group", { name: "Patch" });
  const first = within(patch).getByRole("button", { name: "Comment on line 15" });
  const last = within(patch).getByRole("button", { name: "Comment on line 16" });
  await user.pointer([{ keys: "[MouseLeft>]", target: first }, { target: last }, { keys: "[/MouseLeft]", target: last }]);
  await user.click(await screen.findByRole("button", { name: "Comment" }));
  expect(await screen.findByText("Comment on lines 15–16")).toBeInTheDocument();
});

it("comment-select: Comment adds the review chip with its range and excerpt, ⌘↵ sends it, and the comment stays under its line until removed", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Comment on line 15" }));
  await user.keyboard("{Shift>}");
  await user.click(screen.getByRole("button", { name: "Comment on line 16" }));
  await user.keyboard("{/Shift}");
  await user.click(screen.getByRole("button", { name: "Comment" }));
  const box = screen.getByRole("textbox", { name: "Review comment on auth/redirect.ts line 15–16" });
  expect(screen.getByRole("button", { name: "Comment" })).toBeDisabled();
  await user.type(box, "Does inside() reject //evil.com");
  await user.keyboard("{Control>}{Enter}{/Control}");
  const chip = useComposerChips.getState().chips.t?.[0];
  expect(chip).toMatchObject({
    kind: "review", path: "auth/redirect.ts", line: 15, endLine: 16, comment: "Does inside() reject //evil.com",
    excerpt: "  const next = req.query.next\n  return inside(next) ? next : \"/\"", sourceRevision: "diff:worktree", sourceCwd: "/repo",
  });
  const note = screen.getByRole("note", { name: "Review comment auth/redirect.ts:15–16" });
  expect(note).toHaveTextContent("You · Does inside() reject //evil.com Sent with your next message");
  act(() => useComposerChips.getState().update("t", { ...chip!, comment: "Edited" } as never));
  expect(screen.getByRole("note", { name: "Review comment auth/redirect.ts:15–16" })).toHaveTextContent("Edited");
  await user.click(within(note).getByRole("button", { name: "Remove comment" }));
  expect(useComposerChips.getState().chips.t ?? []).toHaveLength(0);
  expect(screen.queryByRole("note", { name: /Review comment/ })).toBeNull();
});

it("comment-select: Esc cancels a comment without adding anything", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Comment on line 16" }));
  await user.type(screen.getByRole("textbox", { name: /Review comment on/ }), "never mind");
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("textbox", { name: /Review comment on/ })).toBeNull();
  expect(useComposerChips.getState().chips.t ?? []).toHaveLength(0);
});

it("comment-hover: the keyboard moves between lines with the arrows, the gutter holds the line number and +, C comments on the line and Shift extends the range", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  const patch = screen.getByRole("group", { name: "Patch" });
  patch.focus();
  // Rows: hunk, context 14, removed 15, added 15, added 16, context 17.
  await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{ArrowDown}");
  const active = patch.querySelector(".l.hov")!;
  expect(active).toHaveTextContent("const next");
  expect(active.querySelector(".gut .gn")).toHaveTextContent("15");
  expect(active.querySelector(".gut .gp")).toHaveTextContent("+");
  await user.keyboard("{Shift>}{ArrowDown}{/Shift}");
  expect(await screen.findByRole("toolbar", { name: "Selection" })).toBeInTheDocument();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("toolbar", { name: "Selection" })).toBeNull();
  patch.focus();
  await user.keyboard("c");
  expect(await screen.findByRole("textbox", { name: /Review comment on auth\/redirect\.ts line 1[56]/ })).toBeInTheDocument();
});

it("a comment that would make the message too long is refused with the existing message", async () => {
  const user = userEvent.setup();
  setup();
  useUi.getState().setDraft("t", "x".repeat(120_000));
  await open();
  await user.click(screen.getByRole("button", { name: "Comment on line 16" }));
  await user.type(screen.getByRole("textbox", { name: /Review comment on/ }), "hi");
  await user.click(screen.getByRole("button", { name: "Comment" }));
  expect(await screen.findByText("This comment would make your message too long. Shorten it before adding it.")).toBeInTheDocument();
});

// footer: restore and pull request
it("offers Create pull request in the foot, and not outside a Git repository", async () => {
  setup();
  await open();
  expect(await screen.findByRole("button", { name: "Create pull request" })).toBeInTheDocument();
});

it("hides Create pull request where the header's Git menu hides, outside a Git repository", async () => {
  setup();
  vi.spyOn(api, "branches").mockRejectedValue(new Error("not a git repository"));
  await open();
  await waitFor(() => expect(api.branches).toHaveBeenCalled());
  expect(screen.queryByRole("button", { name: "Create pull request" })).toBeNull();
  // With no branches to name, the pair is not drawn either.
  expect(screen.queryByRole("button", { name: /^Compare/ })).toBeNull();
});

it("offers Create pull request from the branch once the working tree is clean after a commit", async () => {
  setup(undefined);
  vi.spyOn(api, "diff").mockImplementation(async (_thread, _signal, scope) => (String(scope).startsWith("branch") ? [REDIRECT] : []));
  await open();
  expect(await screen.findByText("No changes in Working tree.")).toBeInTheDocument();
  expect(await screen.findByRole("button", { name: "Create pull request" })).toBeInTheDocument();
});

it("keeps Create pull request when Hide test files filters a test-only change out of view", async () => {
  setup([TEST]);
  useUi.getState().setPrefs({ diffHideTests: true });
  await open();
  expect(await screen.findByRole("button", { name: "Create pull request" })).toBeInTheDocument();
});

// reveal
it("revealing a file opens it in the view", async () => {
  window.history.replaceState(null, "", "#/threads/t");
  setup();
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "auth/redirect.test.ts", repository_path: "auth/redirect.test.ts" });
  await open();
  act(() => useUi.getState().revealDiff("auth/redirect.test.ts", { threadId: "t", cwd: "/repo" }));
  await waitFor(() => expect(screen.getByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ })).toHaveAttribute("aria-current", "true"));
  await waitFor(() => expect(useUi.getState().diffReveal).toBeNull());
});

// rulings: row actions, paging, empty scopes, lock files, sent comments
// changes-file-menu
it("changes-file-menu: the ⋯ on a file's header offers an internal tab, external editor and Copy path, with no keys, and the list rows have none", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  const header = document.querySelector<HTMLElement>(".fh2")!;
  expect(within(header).getAllByRole("button").map((button) => button.getAttribute("aria-label"))).toEqual(["Open in editor", "Actions for auth/redirect.ts"]);
  expect(within(screen.getByRole("group", { name: "Changed files" })).queryByRole("button", { name: /^Actions for/ })).toBeNull();
  const more = screen.getByRole("button", { name: "Actions for auth/redirect.ts" });
  await user.click(more);
  const menu = await screen.findByRole("menu", { name: "Actions for auth/redirect.ts" });
  expect(more).toHaveAttribute("aria-expanded", "true");
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Open in tab", "Open in editor", "Copy path"]);
  expect(menu.querySelector(".menu-shortcut")).toBeNull();
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("menu", { name: "Actions for auth/redirect.ts" })).toBeNull());
});

it("a file's ⋯ menu copies the path and opens the file in the editor", async () => {
  const user = userEvent.setup();
  setup();
  const write = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText: write } });
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "auth/redirect.ts", repository_path: "auth/redirect.ts" });
  vi.spyOn(api, "editors").mockResolvedValue([{ id: "code", name: "VS Code", launchable: true } as never]);
  const opened = vi.spyOn(api, "openInEditor").mockResolvedValue(undefined);
  await open();
  await user.click(screen.getByRole("button", { name: "Actions for auth/redirect.ts" }));
  await user.click(await screen.findByRole("menuitem", { name: "Copy path" }));
  expect(write).toHaveBeenCalledWith("auth/redirect.ts");
  await user.click(screen.getByRole("button", { name: "Actions for auth/redirect.ts" }));
  await user.click(await screen.findByRole("menuitem", { name: "Open in editor" }));
  await waitFor(() => expect(opened).toHaveBeenCalledWith("t", expect.objectContaining({ path: "auth/redirect.ts" })));
});

// changes-more-files
const MANY = (count: number): FileDiff[] =>
  Array.from({ length: count }, (_, at) => ({ path: `src/f-${String(at).padStart(3, "0")}.ts`, status: "modified", additions: 1, deletions: 0, patch: `@@ -1 +1 @@\n-a\n+b${at}\n` }));

it("keeps a manually opened file when returning with Collapse all files on", async () => {
  setup();
  useUi.getState().setPrefs({ diffFilesCollapsed: true });
  const bookmark: { current: DiffBookmark | null } = { current: null };
  const view = render(<DiffPanel threadId="t" bookmark={bookmark} />);
  await userEvent.setup().click(await screen.findByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ }));
  view.unmount();
  render(<DiffPanel threadId="t" bookmark={bookmark} />);
  expect(await screen.findByRole("group", { name: "Patch" })).toHaveTextContent("new test");
  act(() => useUi.getState().setPrefs({ diffFilesCollapsed: false }));
  act(() => useUi.getState().setPrefs({ diffFilesCollapsed: true }));
  expect(screen.queryByRole("group", { name: "Patch" })).toBeNull();
});

it("restores expanded, filtered lists within a thread and keeps a visible keyboard target", async () => {
  setup([...MANY(62), REDIRECT]);
  const user = userEvent.setup();
  const bookmark: { current: DiffBookmark | null } = { current: null };
  const first = render(<DiffPanel threadId="t" bookmark={bookmark} />);
  await user.type(await screen.findByRole("searchbox", { name: "Filter files" }), "src/");
  await user.click(screen.getByRole("button", { name: "Show 12 more files" }));
  await user.click(rowsOf()[55]!);
  first.unmount();
  const second = render(<DiffPanel threadId="t" bookmark={bookmark} />);
  expect(await screen.findByRole("searchbox", { name: "Filter files" })).toHaveValue("src/");
  expect(rowsOf()).toHaveLength(62);
  expect(rowsOf()[55]).toHaveAttribute("aria-current", "true");
  expect(rowsOf()[55]).toHaveAttribute("tabindex", "0");
  await user.clear(screen.getByRole("searchbox", { name: "Filter files" }));
  expect(rowsOf()).toHaveLength(56);
  await user.type(screen.getByRole("searchbox", { name: "Filter files" }), "auth/");
  expect(rowsOf()).toHaveLength(1);
  expect(rowsOf()[0]).toHaveAttribute("tabindex", "0");
  expect(rowsOf()[0]).not.toHaveAttribute("aria-current");
  second.unmount();
  render(<DiffPanel threadId="other" bookmark={bookmark} />);
  expect(await screen.findByRole("searchbox", { name: "Filter files" })).toHaveValue("");
  expect(rowsOf()).toHaveLength(50);
  expect(rowsOf()[0]).toHaveAttribute("aria-current", "true");
});

it("changes-more-files: a long list shows 50 files, says how many are not shown and a button adds all of them", async () => {
  const user = userEvent.setup();
  setup(MANY(62));
  await open();
  await screen.findByRole("group", { name: "Changed files" });
  expect(rowsOf()).toHaveLength(50);
  expect(screen.getByText("12 more files not shown.")).toBeInTheDocument();
  expect(document.querySelector(".x2n")).toHaveTextContent("+62 −0");
  await user.click(screen.getByRole("button", { name: "Show 12 more files" }));
  expect(rowsOf()).toHaveLength(62);
  expect(screen.queryByText(/more files not shown/)).toBeNull();
  expect(screen.queryByRole("button", { name: /^Show \d+ more/ })).toBeNull();
});

it("a file revealed past the first 50 opens in the list", async () => {
  window.history.replaceState(null, "", "#/threads/t");
  setup(MANY(62));
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "src/f-058.ts", repository_path: "src/f-058.ts" });
  await open();
  await screen.findByRole("group", { name: "Changed files" });
  act(() => useUi.getState().revealDiff("src/f-058.ts", { threadId: "t", cwd: "/repo" }));
  await waitFor(() => expect(screen.getByRole("button", { name: /^Modified src\/f-058\.ts/ })).toHaveAttribute("aria-current", "true"));
  expect(rowsOf()).toHaveLength(59);
  expect(screen.getByText("3 more files not shown.")).toBeInTheDocument();
});

it("a find match past the first 50 opens that file in the list", async () => {
  const user = userEvent.setup();
  setup(MANY(62));
  await open();
  await screen.findByRole("group", { name: "Changed files" });
  screen.getByRole("group", { name: "Patch" }).focus();
  await user.keyboard("{Meta>}f{/Meta}");
  await user.type(await screen.findByRole("searchbox", { name: "Find in diff" }), "b55");
  await waitFor(() => expect(screen.getByRole("button", { name: /^Modified src\/f-055\.ts/ })).toHaveAttribute("aria-current", "true"));
  expect(rowsOf()).toHaveLength(56);
});

it("an empty scope says so and links to the nearest scope", async () => {
  const user = userEvent.setup();
  const diff = setup([]);
  await open();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Commit" }));
  expect(await screen.findByText("No changes in Commit.")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Show Branch changes" }));
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), "branch&base=main"));
});

it.each(["package-lock.json", "pnpm-lock.yaml", "yarn.lock", "Cargo.lock", "dist/app.min.js", "web/styles.min.css"])(
  "%s collapses by name over 200 lines behind the same row",
  async (path) => {
    const body = Array.from({ length: 300 }, (_, at) => `+x${at}`).join("\n");
    setup([{ path, status: "modified", additions: 300, deletions: 0, patch: `@@ -0,0 +1,300 @@\n${body}\n` }]);
    await open();
    expect(await screen.findByText("Large diff: 300 lines not shown.")).toBeInTheDocument();
  },
);

it("a lock file of 200 lines or fewer and an ordinary long file are shown as any other file", async () => {
  const body = (count: number) => Array.from({ length: count }, (_, at) => `+x${at}`).join("\n");
  setup([{ path: "Cargo.lock", status: "modified", additions: 150, deletions: 0, patch: `@@ -0,0 +1,150 @@\n${body(150)}\n` }]);
  await open();
  await screen.findByRole("group", { name: "Changed files" });
  expect(screen.queryByText(/Large diff/)).toBeNull();
});

it("comment-pending: a comment reads Sent with your next message until the message is sent, then Sent to the agent", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Comment on line 16" }));
  await user.type(screen.getByRole("textbox", { name: /Review comment on/ }), "Check this");
  await user.click(screen.getByRole("button", { name: "Comment" }));
  const note = screen.getByRole("note", { name: "Review comment auth/redirect.ts:16" });
  expect(note).toHaveTextContent("You · Check this Sent with your next message");
  expect(note.previousElementSibling).toHaveTextContent("inside(next)");
  expect(within(note).getAllByRole("button").map((button) => button.textContent)).toEqual(["Remove comment"]);
  act(() => useComposerChips.getState().consume("t", useComposerChips.getState().chips.t!));
  const after = screen.getByRole("note", { name: "Review comment auth/redirect.ts:16" });
  expect(after).toHaveTextContent("Sent to the agent");
  expect(within(after).queryByRole("button", { name: "Remove comment" })).toBeNull();
});

it("comment-thread: a sent comment stays under its line as You, its text and Sent to the agent, with no reply or resolve", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Comment on line 16" }));
  await user.type(screen.getByRole("textbox", { name: /Review comment on/ }), "Does inside() reject //evil.com");
  await user.click(screen.getByRole("button", { name: "Comment" }));
  act(() => useComposerChips.getState().consume("t", useComposerChips.getState().chips.t!));
  const note = screen.getByRole("note", { name: "Review comment auth/redirect.ts:16" });
  expect(note).toHaveTextContent("You · Does inside() reject //evil.com Sent to the agent");
  // It sits directly under the line it is on.
  expect(note.previousElementSibling).toHaveTextContent("inside(next)");
  expect(within(note).queryByRole("button")).toBeNull();
});

// review fixes
it("picking another file while find has a match keeps that file; only stepping opens the match's file", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  screen.getByRole("group", { name: "Patch" }).focus();
  await user.keyboard("{Control>}f{/Control}");
  await user.type(await screen.findByRole("searchbox", { name: "Find in diff" }), "e");
  await screen.findByText(/^1 of \d+$/);
  await user.click(screen.getByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ }));
  expect(screen.getByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ })).toHaveAttribute("aria-current", "true");
  await user.click(screen.getByRole("button", { name: "Next match" }));
  await waitFor(() => expect(screen.getByRole("button", { name: /^Modified auth\/redirect\.ts/ })).toHaveAttribute("aria-current", "true"));
});

it("⌘F opens the find bar even when Collapse all files leaves no file open", async () => {
  const user = userEvent.setup();
  setup();
  useUi.getState().setPrefs({ diffFilesCollapsed: true });
  await open();
  screen.getByRole("group", { name: "Changed files" }).querySelector<HTMLElement>("button.fli")!.focus();
  await user.keyboard("{Control>}f{/Control}");
  expect(await screen.findByRole("searchbox", { name: "Find in diff" })).toBeInTheDocument();
});

it("find does not count lines that are cut off or collapsed until Show anyway draws them", async () => {
  const user = userEvent.setup();
  const body = Array.from({ length: 300 }, () => "+needle").join("\n");
  setup([{ path: "package-lock.json", status: "modified", additions: 300, deletions: 0, patch: `@@ -0,0 +1,300 @@\n${body}\n` }]);
  await open();
  screen.getByRole("group", { name: "Changed files" }).querySelector<HTMLElement>("button.fli")!.focus();
  await user.keyboard("{Control>}f{/Control}");
  await user.type(await screen.findByRole("searchbox", { name: "Find in diff" }), "needle");
  expect(await screen.findByText("No matches")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Show anyway" }));
  expect(await screen.findByText("1 of 300")).toBeInTheDocument();
});

it("a Branch scope offers no Rendered, since the checkout is not the branch tip", async () => {
  const user = userEvent.setup();
  setup([{ path: "docs/login.md", status: "modified", additions: 1, deletions: 0, patch: "@@ -1 +1,2 @@\n # Login\n+Sign in.\n" }]);
  await open();
  expect(screen.getByRole("radiogroup", { name: "View" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Branch" }));
  await waitFor(() => expect(screen.queryByRole("radiogroup", { name: "View" })).toBeNull());
});

it("comments are reachable by keyboard: the arrows carry focus to a line's button, which Enter opens, and the hint is announced", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  const patch = screen.getByRole("group", { name: "Patch" });
  expect(patch).toHaveAccessibleDescription(/Arrow keys move between lines, C comments/);
  patch.focus();
  await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{ArrowDown}");
  const button = screen.getByRole("button", { name: "Comment on line 15" });
  expect(button).toHaveFocus();
  expect(button).toHaveAttribute("tabindex", "0");
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("textbox", { name: /Review comment on/ })).toBeInTheDocument();
});

// E19: a turn's change list is read-only per file; the only restore is the whole-turn one, and it asks first.
it("a turn shows its files without a per-file restore, and the whole-turn restore changes nothing until confirmed", async () => {
  const user = userEvent.setup();
  setup();
  vi.spyOn(api, "checkpoints").mockResolvedValue([{ run_id: "r1", start: "s1", end: "e1", created_at: "2026-11-12T14:12:00" }]);
  const restore = vi.spyOn(api, "restoreWorkspace").mockResolvedValue(undefined);
  await open();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Turn" }));
  await user.click(within(await screen.findByRole("menu", { name: "Turn" })).getByRole("menuitem", { name: /^Turn 1/ }));
  await screen.findByRole("button", { name: "Restore files to before this response" });
  const restoreButtons = screen.getAllByRole("button", { name: /^Restore / }).map((b) => b.getAttribute("aria-label") ?? b.textContent?.trim());
  expect(restoreButtons).toEqual(["Restore files to before this response"]);
  await user.click(screen.getByRole("button", { name: "Restore files to before this response" }));
  expect(await screen.findByRole("dialog", { name: "Restore files?" })).toBeInTheDocument();
  expect(restore).not.toHaveBeenCalled();
});

// multi-repository thread: files grouped by repository, and nothing changes for any other thread
it("groups the files by repository only when the service reports repositories for the thread, reading each repository's diff with its own repo_id", async () => {
  const diff = setup();
  const feed: FileDiff = { path: "calendar/feed.ts", status: "modified", additions: 3, deletions: 0, patch: "@@ -1,1 +1,4 @@\n same\n+a\n+b\n+c\n" };
  // The service answers one repository's files per read: the primary (the project's id) with no repo_id, the other with its own.
  diff.mockImplementation(async (_thread, _signal, _scope, repoId) => (repoId === "p" ? [feed] : [REDIRECT, TEST]));
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "e", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  const { createReposMock } = await import("../../../../mock/repos");
  const { setReposApi } = await import("../../repos");
  setReposApi(createReposMock({ threads: { t: [
    { repo_id: "e", name: "orbyn-engineering", branch: "fix/login", added: 4, deleted: 3, trusted: true, files: ["auth/redirect.ts", "auth/redirect.test.ts"] },
    { repo_id: "p", name: "orbyn-planner", branch: "fix/login", added: 3, deleted: 0, trusted: true, files: ["calendar/feed.ts"] },
  ] } }));
  try {
    await open();
    await waitFor(() => expect(rowsOf()).toHaveLength(3));
    expect(screen.getByRole("heading", { name: /orbyn-engineering/ })).toBeVisible();
    expect(screen.getByRole("heading", { name: /orbyn-planner/ })).toBeVisible();
    expect(diff.mock.calls.some((call) => call[3] === "p")).toBe(true);
    expect(diff.mock.calls.some((call) => call[3] === "e")).toBe(false);
  } finally {
    setReposApi(null);
  }
});

it("does not read an untrusted repository's diff, and lists the rest", async () => {
  const diff = setup();
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "e", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  const { createReposMock } = await import("../../../../mock/repos");
  const { setReposApi } = await import("../../repos");
  setReposApi(createReposMock({ threads: { t: [
    { repo_id: "e", name: "orbyn-engineering", branch: "fix/login", added: 4, deleted: 3, trusted: true },
    { repo_id: "p", name: "orbyn-planner", branch: "fix/login", added: 0, deleted: 0, trusted: false },
  ] } }));
  try {
    await open();
    expect(await screen.findByRole("heading", { name: /orbyn-engineering/ })).toBeVisible();
    expect(rowsOf()).toHaveLength(2);
    expect(diff.mock.calls.some((call) => call[3] === "p")).toBe(false);
  } finally {
    setReposApi(null);
  }
});

it("keeps one flat list for a thread the service reports no repositories for", async () => {
  setup();
  await open();
  expect(screen.queryByRole("heading", { name: /orbyn/ })).toBeNull();
  expect(rowsOf()).toHaveLength(2);
});

it("tells two README.md files in different repositories apart: one is open, its header names the repository, and picking the other opens that one", async () => {
  const readme = (line: string): FileDiff => ({ path: "README.md", status: "modified", additions: 1, deletions: 0, patch: `@@ -1,1 +1,2 @@\n same\n+${line}\n` });
  const diff = setup();
  diff.mockImplementation(async (_thread, _signal, _scope, repoId) => [readme(repoId === "p" ? "planner line" : "engineering line")]);
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "e", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  const { createReposMock } = await import("../../../../mock/repos");
  const { setReposApi } = await import("../../repos");
  setReposApi(createReposMock({ threads: { t: [
    { repo_id: "e", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
    { repo_id: "p", name: "orbyn-planner", branch: "fix/login", added: 1, deleted: 0, trusted: true },
  ] } }));
  try {
    const user = userEvent.setup();
    await open();
    await screen.findByRole("heading", { name: /orbyn-planner/ });
    expect(rowsOf().filter((row) => row.getAttribute("aria-current") === "true")).toHaveLength(1);
    expect(rowsOf()[0]).toHaveAttribute("aria-current", "true");
    expect(await screen.findByText("engineering line")).toBeVisible();
    expect(document.querySelector(".fh2 .repo-pill")).toHaveTextContent("orbyn-engineering");
    await user.click(rowsOf()[1]!);
    expect(await screen.findByText("planner line")).toBeVisible();
    expect(screen.queryByText("engineering line")).toBeNull();
    expect(rowsOf().map((row) => row.getAttribute("aria-current"))).toEqual([null, "true"]);
    expect(document.querySelector(".fh2 .repo-pill")).toHaveTextContent("orbyn-planner");
  } finally {
    setReposApi(null);
  }
});

it("draws no repository label in the file header for a thread in one repository", async () => {
  setup();
  await open();
  expect(document.querySelector(".fh2 .repo-pill")).toBeNull();
});

it("clamps the commit picker width to fit inside a 390px viewport", async () => {
  const priorWidth = window.innerWidth;
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: 390 });
  try {
    const user = userEvent.setup();
    setup(undefined, { width: 390 });
    vi.spyOn(api, "commits").mockResolvedValue([
      { sha: "a3f9c21".padEnd(40, "0"), author: "Jo Smith", date: new Date().toISOString(), subject: "Use next for the redirect" },
    ]);
    await open();
    await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
    await user.click(await screen.findByRole("menuitem", { name: "Commit" }));
    const picker = await screen.findByRole("menu", { name: "Commit" });
    expect(picker.style.minWidth).toBe("374px");
  } finally {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
  }
});

it("switches between Line and Semantic diff modes, handles Line diff fallback, and jumps to line or switches back to Line mode", async () => {
  const user = userEvent.setup();
  setup();
  useWorkspace.setState({
    threads: {
      t: { id: "t", project_id: "p1", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never,
    },
  });
  const openSpy = vi.spyOn(editorModule, "openInEditor").mockResolvedValue(undefined);
  const semDiffSpy = vi.spyOn(panelsApi, "semDiff").mockResolvedValue({
    available: true,
    local_only: true,
    version: "0.4.2",
    range: null,
    staged: false,
    summary: { file_count: 1, added: 0, modified: 1, deleted: 0, renamed: 0, moved: 0, reordered: 0, total: 1 },
    changes: [
      {
        entity_id: "e1",
        change_type: "modified",
        entity_type: "function",
        entity_name: "after",
        file_path: "auth/redirect.ts",
        old_file_path: null,
        old_entity_name: null,
        start_line: 14,
        end_line: 18,
        old_start_line: 14,
        old_end_line: 17,
        structural_change: true,
      },
    ],
    fallback_reason: null,
  });
  vi.spyOn(panelsApi, "semImpact").mockResolvedValue({
    available: true,
    local_only: true,
    version: "0.4.2",
    target: "after",
    tests_only: false,
    affected_entities: [
      {
        entity_id: "c1",
        entity_type: "function",
        name: "callWithoutLine",
        file_path: "auth/redirect.test.ts",
        start_line: null,
        end_line: null,
      },
    ],
    affected_tests: [],
    affected_files: ["auth/redirect.test.ts"],
    fallback_reason: null,
  });

  await open();
  await user.click(screen.getByRole("button", { name: "Semantic" }));
  expect(await screen.findByText("after")).toBeInTheDocument();

  // Jumping with a line number calls openInEditor.
  await user.click(screen.getByRole("button", { name: /Jump to after at L14/ }));
  expect(openSpy).toHaveBeenCalledWith("t", "auth/redirect.ts", 14, undefined);

  // Jumping to a caller with line == null switches back to Line mode and selects that file.
  await user.click(screen.getByRole("button", { name: "Callers" }));
  await user.click(await screen.findByRole("button", { name: /auth\/redirect\.test\.ts/ }));
  expect(await screen.findByRole("group", { name: "Changed files" })).toBeInTheDocument();
  expect(screen.getByRole("group", { name: "Patch" })).toHaveTextContent("new test");

  // Switching to Semantic when sem is unavailable offers Line diff fallback.
  semDiffSpy.mockResolvedValueOnce({
    available: false,
    local_only: true,
    version: null,
    range: null,
    staged: false,
    summary: { file_count: 0, added: 0, modified: 0, deleted: 0, renamed: 0, moved: 0, reordered: 0, total: 0 },
    changes: [],
    fallback_reason: "sem binary not found",
  });
  await user.click(screen.getByRole("button", { name: "Semantic" }));
  const note = await screen.findByRole("note", { name: /Graceful fallback/ });
  await user.click(within(note).getByRole("button", { name: "Line diff" }));
  expect(await screen.findByRole("group", { name: "Changed files" })).toBeInTheDocument();
});
