import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { dataChanged } from "../../api/shell";
import { followVcsBranch } from "../../api/vcsBranch";
import type { FileContent, Project, Thread } from "../../api/types";
import type { ExplorerWorktree } from "../../generated/ExplorerWorktree";
import { startDataRefresh } from "../../lib/dataRefresh";
import { useWorkspace } from "../../product/state/workspace";
import { IdeWorkspace, locate } from "./IdeWorkspace";
import { useIdeMode } from "./ideModeStore";
import { previousSelection, remember } from "./session/codeRecovery";
import { pendingCodeChanges, sessionFor, type CodeSession } from "./session/codeSession";
import { type CodeRoot } from "./api";

const api = vi.hoisted(() => ({
  codeRoots: vi.fn(), tree: vi.fn(), read: vi.fn(), save: vi.fn(), search: vi.fn(),
  diff: vi.fn(), stage: vi.fn(), fileAction: vi.fn(), terminals: vi.fn(),
}));
vi.mock("../../api/vcsBranch", () => ({ followVcsBranch: vi.fn() }));
vi.mock("./api", () => ({ checkoutApi: () => api, codeRoots: api.codeRoots }));
vi.mock("../repos", () => ({ useRepos: () => ({ view: null }), canPickFolder: () => false }));
vi.mock("../../lib/useLayout", () => ({ useLayoutWidth: () => window.innerWidth < 900 ? "small" : "wide" }));
vi.mock("./CodeEditor", () => ({
  CodeEditor: ({ session, doc, locked }: { session: CodeSession; doc: { file: FileContent; text: string }; locked: boolean }) =>
    <textarea aria-label={doc.file.path} readOnly={locked} value={doc.text}
      onChange={event => session.update(doc.file.path, { text: event.target.value, pinned: true })} />,
}));
vi.mock("./terminal/CodeTerminal", () => ({
  CodeTerminal: ({ root, readOnly, onClose }: { root: CodeRoot; readOnly?: boolean; onClose(): void }) =>
    <button type="button" data-readonly={readOnly ? "true" : "false"} onClick={onClose}>Close shell {root.worktreeId}</button>,
}));

const main: ExplorerWorktree = {
  id: "wt-main", path: "/app", branch: "main", name: "app", checkout_revision: "rev",
  is_main: true, detached: false, head: "abc", is_subfolder: false, read_only: false,
  read_only_reason: null, dirty: null, threads: [],
};
const linked = { ...main, id: "wt-other", path: "/app-wt/feature", is_main: false };
const file = (path: string, content = "original", revision = "one"): FileContent =>
  ({ path, content, revision, read_only: false, size: 8, max_bytes: 1024, binary: false, truncated: false });
let sequence = 0;
let project: Project;
let root: CodeRoot;

beforeEach(() => {
  vi.resetAllMocks();
  project = { id: "code-" + ++sequence, name: "Atlas", path: "/app", trusted: true,
    is_git: true, created_at: "", managed: false, scratch: false };
  root = { projectId: project.id, worktreeId: main.id, revision: "rev" };
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  useIdeMode.setState({ location: null, localMode: "ide", status: null });
  api.codeRoots.mockResolvedValue({ project_id: project.id, git: true, worktrees: [main] });
  api.tree.mockResolvedValue({ entries: [{ path: "a.ts", name: "a.ts", kind: "file" }] });
  api.read.mockImplementation(async (path: string) => file(path));
  api.save.mockImplementation(async ({ path, content }) => file(path, content, "two"));
  api.diff.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  sessionStorage.clear();
  window.location.hash = "";
  useIdeMode.setState({ location: null, localMode: "ade" });
  useWorkspace.setState({ projects: { data: null, loading: false, error: null }, threads: {} });
});

async function open() {
  const view = render(<IdeWorkspace />);
  fireEvent.click(screen.getByRole("button", { name: /Atlas/ }));
  fireEvent.click(await screen.findByRole("button", { name: "a.ts" }));
  await screen.findByRole("textbox", { name: "a.ts" });
  // Workbench binds its window keydown listener in a passive effect; let that effect run before a test fires a shortcut.
  await act(async () => {});
  return view;
}

/** Flush passive effects before a window shortcut, so the capture listener is attached even on a loaded worker. */
async function pressSaveShortcut() {
  await act(async () => {});
  fireEvent.keyDown(window, { key: "s", ctrlKey: true });
}

describe("Code", () => {
  it("explains missing service support and waits for a revision before opening Code", async () => {
    api.codeRoots.mockResolvedValueOnce({ git: true, worktrees: [{ ...main, checkout_revision: undefined }] });
    render(<IdeWorkspace />);
    fireEvent.click(screen.getByRole("button", { name: /Atlas/ }));
    expect(await screen.findByText("Couldn’t load checkout. Refresh or update Orbyn.")).toBeVisible();
    expect(api.tree).not.toHaveBeenCalled();
    expect(followVcsBranch).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Terminal" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Refresh checkout" }));
    expect(await screen.findByRole("button", { name: "a.ts" })).toBeVisible();
  });

  it.each([
    { reason: "empty list", worktrees: [] },
    { reason: "missing folder", worktrees: [{ ...main, checkout_revision: undefined, read_only: true, read_only_reason: "missing" }] },
    { reason: "another checkout has a revision", worktrees: [{ ...main, checkout_revision: undefined }, linked] },
  ])("keeps the ordinary unavailable state for $reason", async ({ worktrees }) => {
    api.codeRoots.mockResolvedValueOnce({ git: true, worktrees });
    render(<IdeWorkspace />);
    fireEvent.click(screen.getByRole("button", { name: /Atlas/ }));
    expect(await screen.findByRole("heading", { name: "Checkout unavailable" })).toBeVisible();
    expect(screen.queryByText(/update Orbyn/i)).not.toBeInTheDocument();
    expect(api.tree).not.toHaveBeenCalled();
  });

  it("follows only the active checkout branch and releases the watch when Code closes", async () => {
    const stop = vi.fn();
    vi.mocked(followVcsBranch).mockReturnValue(stop);
    const view = await open();
    const [pairs, update] = vi.mocked(followVcsBranch).mock.calls[0]!;
    expect(pairs).toEqual([[project.id, main.id]]);
    const event = { project_id: project.id, worktree_id: main.id, head: "def", branch: "next",
      detached: false, upstream: null, ahead: 0, behind: 0 };
    act(() => update({ ...event, worktree_id: linked.id }));
    expect(screen.getByRole("button", { name: "main" })).toBeVisible();
    act(() => update(event));
    expect(screen.getByRole("button", { name: "next" })).toBeVisible();
    act(() => update({ ...event, branch: null, detached: true }));
    expect(screen.getByRole("button", { name: "def" })).toBeVisible();
    view.unmount();
    expect(stop).toHaveBeenCalledTimes(1);
  });


  it("uses no thread UI, guards dirty tabs and restores edits after returning", async () => {
    const view = await open();
    expect(screen.queryByText(/thread|assistant|chat/i)).not.toBeInTheDocument();
    const input = screen.getByRole("textbox", { name: "a.ts" });
    fireEvent.change(input, { target: { value: "keep this" } });
    fireEvent.click(screen.getByRole("button", { name: /Close a.ts, unsaved/ }));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    view.unmount();
    render(<IdeWorkspace />);
    expect(await screen.findByRole("textbox", { name: "a.ts" })).toHaveValue("keep this");
    await pressSaveShortcut();
    await waitFor(() => expect(api.save).toHaveBeenCalledWith({ path: "a.ts", content: "keep this", base_revision: "one" }));
    expect(api.read).toHaveBeenCalledTimes(1);
  });

  it("compares a stale save and retries only against the reviewed revision", async () => {
    await open();
    api.save.mockRejectedValueOnce({ code: "file_conflict" });
    api.read.mockResolvedValueOnce(file("a.ts", "disk edit", "external"));
    fireEvent.change(screen.getByRole("textbox", { name: "a.ts" }), { target: { value: "local edit" } });
    fireEvent.click(screen.getByRole("button", { name: "Save file" }));
    fireEvent.click(await screen.findByRole("button", { name: "Compare files" }));
    expect(screen.getByText("disk edit")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Save my version" }));
    await waitFor(() => expect(api.save).toHaveBeenLastCalledWith({ path: "a.ts", content: "local edit", base_revision: "external" }));
  });

  it("opens the checkout terminal on demand and resizes it by keyboard", async () => {
    window.localStorage.removeItem("orbyn.ide.terminalHeight");
    await open();
    expect(screen.queryByRole("separator", { name: "Resize terminal" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Terminal" }));
    const shell = await screen.findByRole("button", { name: "Close shell wt-main" });
    const separator = screen.getByRole("separator", { name: "Resize terminal" });
    fireEvent.keyDown(separator, { key: "ArrowUp", shiftKey: true });
    expect(shell.parentElement).toHaveStyle({ height: "288px" });
    fireEvent.click(shell);
    expect(shell).not.toBeInTheDocument();
  });

  it("only opens the requested checkout and preserves the source line and column", async () => {
    const request = { project_id: project.id, path: "a.ts", line: 7, column: 9, switch_to_ide: true, worktreePath: linked.path };
    expect(locate([main], request)).toBeNull();
    expect(locate([main, linked], { ...request, path: "../outside" })).toBeNull();
    api.codeRoots.mockResolvedValue({ git: true, worktrees: [main, linked] });
    await useIdeMode.getState().openInIde(request);
    render(<IdeWorkspace />);
    await screen.findByRole("textbox", { name: "a.ts" });
    expect(sessionFor({ ...root, worktreeId: linked.id }).find("a.ts")?.jump).toEqual({ line: 7, column: 9, claimFocus: expect.any(Function), revealEditor: expect.any(Function) });
    expect(sessionFor(root).find("a.ts")).toBeUndefined();
  });

  it.each(["Terminal", "Search"])("keeps %s visible when a delayed Chat link opens on a narrow screen", async pane => {
    vi.stubGlobal("innerWidth", 760);
    let finish!: () => void;
    api.read.mockImplementationOnce(() => new Promise(resolve => { finish = () => resolve(file("a.ts")); }));
    await useIdeMode.getState().openInIde({ project_id: project.id, path: "a.ts", line: 1, column: 1, switch_to_ide: true });
    render(<IdeWorkspace />);
    await screen.findByText("Opening a.ts…");
    if (pane === "Terminal") fireEvent.keyDown(document.body, { key: "`", ctrlKey: true });
    else {
      const search = screen.getByRole("tab", { name: "Search" });
      fireEvent.pointerDown(search);
      fireEvent.click(search);
    }
    const tool = pane === "Terminal"
      ? await screen.findByRole("button", { name: "Close shell wt-main" })
      : await screen.findByRole("complementary", { name: "Search" });
    await act(async () => finish());
    expect(sessionFor(root).store.getState().active).toBe("a.ts");
    expect(tool).toBeVisible();
  });

  it.each([true, false])("only reveals an uninterrupted link on successful read (success %s)", async success => {
    vi.stubGlobal("innerWidth", 760);
    if (!success) api.read.mockRejectedValueOnce(new Error("File unavailable"));
    await useIdeMode.getState().openInIde({ project_id: project.id, path: "a.ts", line: 1, column: 1, switch_to_ide: true });
    render(<IdeWorkspace />);
    if (success) {
      expect(await screen.findByRole("textbox", { name: "a.ts" })).toBeVisible();
      expect(screen.queryByRole("complementary", { name: "Explorer" })).toBeNull();
    } else {
      expect(await screen.findByText("File unavailable")).toBeVisible();
      expect(screen.getByRole("complementary", { name: "Explorer" })).toBeVisible();
    }
  });

  it("retains edits made during a save, without changing another checkout", async () => {
    const session = sessionFor(root);
    await session.open("a.ts");
    session.update("a.ts", { text: "first" });
    let complete!: (value: FileContent) => void;
    api.save.mockImplementationOnce(() => new Promise<FileContent>(resolve => { complete = resolve; }));
    const pending = session.save("a.ts");
    session.update("a.ts", { text: "second" });
    await act(async () => { complete(file("a.ts", "first", "saved")); await pending; });
    expect(session.find("a.ts")).toMatchObject({ text: "second", file: { revision: "saved", content: "first" } });
    expect(sessionFor({ ...root, revision: "new" }).find("a.ts")).toBeUndefined();
  });

  it("blocks edit and stage controls when a worker owns the checkout", async () => {
    api.codeRoots.mockResolvedValue({ git: true, worktrees: [{ ...main, threads: [{ running: true }] }] });
    await open();
    expect(screen.getByRole("textbox", { name: "a.ts" })).toHaveAttribute("readonly");
    expect(screen.getByRole("button", { name: "New file" })).toBeDisabled();
    api.diff.mockResolvedValueOnce([]).mockResolvedValueOnce([{ path: "a.ts", status: "modified", patch: "+a", additions: 1, deletions: 0 }]);
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    expect(await screen.findByRole("button", { name: "Stage a.ts" })).toBeDisabled();
  });
});

it("refreshes checkout ownership and restores editing after a run without dropping the draft or its base", async () => {
  await open();
  const editor = screen.getByRole("textbox", { name: "a.ts" });
  fireEvent.change(editor, { target: { value: "local edit" } });
  api.codeRoots.mockResolvedValueOnce({ git: true, worktrees: [{ ...main, threads: [{ running: true }] }] });
  fireEvent.click(screen.getByRole("button", { name: "Refresh files" }));
  await waitFor(() => expect(editor).toHaveAttribute("readonly"));
  expect(screen.getByRole("button", { name: "New file" })).toBeDisabled();
  api.read.mockResolvedValueOnce({ ...file("a.ts", "another edit", "disk"), read_only: true });
  fireEvent.click(screen.getByRole("button", { name: "Refresh checkout" }));
  await waitFor(() => expect(sessionFor(root).find("a.ts")?.file.read_only).toBe(true));
  expect(screen.getByRole("button", { name: "New file" })).toBeEnabled();
  expect(editor).toHaveValue("local edit");
  api.read.mockResolvedValueOnce(file("a.ts", "worker edit", "worker-revision"));
  fireEvent.click(screen.getByRole("button", { name: "Refresh files" }));
  await waitFor(() => expect(editor).not.toHaveAttribute("readonly"));
  expect(editor).toHaveValue("local edit");
  expect(sessionFor(root).find("a.ts")?.file.revision).toBe("one");
  await pressSaveShortcut();
  await waitFor(() => expect(api.save).toHaveBeenCalledWith({ path: "a.ts", content: "local edit", base_revision: "one" }));
});

it("unlocks an open file originally read while a worker owned the checkout", async () => {
  api.codeRoots.mockResolvedValueOnce({ git: true, worktrees: [{ ...main, threads: [{ running: true }] }] });
  api.read.mockResolvedValueOnce({ ...file("a.ts"), read_only: true });
  await open();
  const editor = screen.getByRole("textbox", { name: "a.ts" });
  expect(editor).toHaveAttribute("readonly");
  fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
  fireEvent.click(await screen.findByRole("button", { name: "Refresh changes" }));
  await waitFor(() => expect(editor).not.toHaveAttribute("readonly"));
  expect(api.codeRoots).toHaveBeenCalledTimes(2);
});

it("does not save the previous editor behind a diff on either platform", async () => {
  await open();
  fireEvent.change(screen.getByRole("textbox", { name: "a.ts" }), { target: { value: "hidden edit" } });
  act(() => sessionFor(root).store.setState({ diff: { path: "b.ts", patch: "+diff", additions: 1, deletions: 0, status: "modified" } }));
  expect(screen.queryByRole("button", { name: "Save file" })).toBeNull();
  await act(async () => {});
  fireEvent.keyDown(window, { key: "s", ctrlKey: true });
  fireEvent.keyDown(window, { key: "s", metaKey: true });
  expect(api.save).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Close diff" }));
  expect(await screen.findByRole("textbox", { name: "a.ts" })).toHaveValue("hidden edit");
});

it.each([
  { case: "project list", payload: [{ id: "p", name: "Atlas", path: "/missing" }] },
  { case: "missing patch", payload: [{ path: "a.ts", status: "added", additions: 1, deletions: 0 }] },
  { case: "bad path", payload: [{ path: "../outside", status: "added", additions: 1, deletions: 0, patch: "" }] },
  { case: "missing list", payload: null },
])("keeps a $case response inside Source Control and retries without losing edits", async ({ payload }) => {
  await open();
  const editor = screen.getByRole("textbox", { name: "a.ts" });
  fireEvent.change(editor, { target: { value: "unsaved" } });
  api.diff.mockResolvedValueOnce([]).mockResolvedValueOnce(payload);
  fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t read changes");
  expect(screen.queryByText("Working tree clean")).toBeNull();
  expect(screen.queryByRole("button", { name: /^Stage / })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(await screen.findByText("Working tree clean")).toBeVisible();
  expect(editor).toHaveValue("unsaved");
  expect(api.stage).not.toHaveBeenCalled();
});

it("keeps conflict rows unique and stages only the indicated literal path", async () => {
  await open();
  const file = { path: "both.ts", status: "modified", additions: 0, deletions: 0, patch: "diff --cc both.ts" };
  api.diff.mockResolvedValueOnce([]).mockResolvedValueOnce([file, { ...file, patch: "duplicate" }]);
  fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
  const stage = await screen.findByRole("button", { name: "Stage both.ts" });
  expect(screen.getByTitle("conflicted")).toHaveTextContent("Conflict");
  api.stage.mockRejectedValueOnce(new Error("Index is locked"));
  fireEvent.click(stage);
  expect(await screen.findByRole("alert")).toHaveTextContent("Index is locked");
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(await screen.findByText("Working tree clean")).toBeVisible();
  expect(api.stage).toHaveBeenCalledExactlyOnceWith({ path: "both.ts", staged: true });
});

it("treats Code as read-only in a plain browser without desktop auth, gates terminals, and shows an honest notice", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  await open();
  expect(screen.getByText(/Viewing in browser — editing, Git staging, and terminals require the Orbyn desktop app/)).toBeVisible();
  expect(screen.getByRole("textbox", { name: "a.ts" })).toHaveAttribute("readonly");
  expect(screen.getByRole("button", { name: "New file" })).toBeDisabled();
  const termButton = screen.getByRole("button", { name: "Terminal" });
  expect(termButton).toBeDisabled();
  fireEvent.click(termButton);
  fireEvent.keyDown(window, { key: "`", ctrlKey: true });
  fireEvent.keyDown(window, { key: "j", ctrlKey: true });
  // Even a restored terminal=true flag must never mount CodeTerminal or hit Person-enforced terminal routes.
  act(() => sessionFor(root).store.setState({ terminal: true }));
  expect(screen.queryByRole("button", { name: /Close shell/ })).toBeNull();
  expect(api.terminals).not.toHaveBeenCalled();
  api.diff.mockResolvedValueOnce([]).mockResolvedValueOnce([{ path: "a.ts", status: "modified", patch: "+a", additions: 1, deletions: 0 }]);
  fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
  expect(await screen.findByRole("button", { name: "Stage a.ts" })).toBeDisabled();
  expect(api.save).not.toHaveBeenCalled();
  expect(api.fileAction).not.toHaveBeenCalled();
  expect(api.stage).not.toHaveBeenCalled();
});

it("falls back to the primary worktree when the remembered worktree was deleted and clears the stale ID", async () => {
  const deletedSession = sessionFor({ projectId: project.id, worktreeId: "wt-deleted", revision: "old-rev" });
  await deletedSession.open("a.ts", true);
  deletedSession.update("a.ts", { text: "orphaned" });
  remember("root", { project: project.id, worktree: "wt-deleted", revision: "old-rev" });
  api.codeRoots.mockResolvedValue({ project_id: project.id, git: true, worktrees: [main] });

  render(<IdeWorkspace />);
  expect(await screen.findByRole("button", { name: "a.ts" })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "Checkout unavailable" })).toBeNull();
  await waitFor(() => expect(previousSelection()?.worktree).toBe(main.id));
  expect(pendingCodeChanges().some(change => change.session.root.worktreeId === "wt-deleted")).toBe(false);
  expect(screen.getByRole("region", { name: "Recovered unsaved edits" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Review drafts" }));
  const dialog = screen.getByRole("dialog", { name: "Recovered unsaved edits" });
  expect(dialog).toBeVisible();
  expect(dialog).toHaveTextContent("wt-deleted");
  expect(dialog).toHaveTextContent("rev old-rev");
  expect(screen.getByLabelText("Recovered unsaved text in a.ts")).toHaveValue("orphaned");
  expect(api.save).not.toHaveBeenCalled();
});

it("opens subfolder Git checkouts where is_main is false and is_subfolder is true", async () => {
  const subfolder: ExplorerWorktree = { ...main, id: "wt-sub", path: "/app/sub", is_main: false, is_subfolder: true };
  expect(locate([subfolder], { project_id: project.id, path: "a.ts", line: null, column: null, switch_to_ide: true })).toEqual({ row: subfolder, path: "a.ts" });
  api.codeRoots.mockResolvedValueOnce({ project_id: project.id, git: true, worktrees: [subfolder] });
  render(<IdeWorkspace />);
  fireEvent.click(screen.getByRole("button", { name: /Atlas/ }));
  expect(await screen.findByRole("button", { name: "a.ts" })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "Checkout unavailable" })).toBeNull();
});

it("keeps Workbench, unsaved edits, and live terminals mounted on transient codeRoots refresh failures", async () => {
  await open();
  const editor = screen.getByRole("textbox", { name: "a.ts" });
  fireEvent.change(editor, { target: { value: "still here" } });
  fireEvent.click(screen.getByRole("button", { name: "Terminal" }));
  const shell = await screen.findByRole("button", { name: "Close shell wt-main" });

  api.codeRoots.mockRejectedValueOnce(new Error("temporary network blip"));
  fireEvent.click(screen.getByRole("button", { name: "Refresh checkout" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("temporary network blip");
  expect(screen.getByRole("textbox", { name: "a.ts" })).toHaveValue("still here");
  expect(shell).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(screen.queryByText(/temporary network blip/)).toBeNull());
  expect(screen.getByRole("textbox", { name: "a.ts" })).toHaveValue("still here");
});

it("syncs live two-way agent locks, names the blocking thread with View thread, and unlocks without losing drafts", async () => {
  await open();
  const editor = screen.getByRole("textbox", { name: "a.ts" });
  fireEvent.change(editor, { target: { value: "my draft" } });

  // Same-project blocker contract (#4756): blocking_thread_id populated even while read_only is false.
  api.codeRoots.mockResolvedValueOnce({
    project_id: project.id,
    git: true,
    worktrees: [{ ...main, read_only: false, read_only_reason: null, blocking_thread_id: "t-9", blocking_thread_title: "Refactor billing" }],
  });
  act(() => {
    useWorkspace.setState({
      threads: {
        "t-9": { id: "t-9", project_id: project.id, title: "Refactor billing", cwd: "/app", active_run: { id: "r-1" } } as unknown as Thread,
      },
    });
  });

  expect(await screen.findByText(/Refactor billing/)).toBeVisible();
  expect(editor).toHaveAttribute("readonly");
  expect(screen.getByRole("button", { name: "New file" })).toBeDisabled();

  // Clicking View chat navigates to the blocking chat and switches to Chat mode.
  fireEvent.click(screen.getByRole("button", { name: "View chat" }));
  expect(window.location.hash).toBe("#/threads/t-9");
  expect(useIdeMode.getState().localMode).toBe("ade");

  // When the agent finishes, Code refreshes automatically and unlocks without losing the draft.
  api.codeRoots.mockResolvedValueOnce({ project_id: project.id, git: true, worktrees: [main] });
  api.read.mockResolvedValueOnce(file("a.ts", "original", "one"));
  act(() => {
    useWorkspace.setState({
      threads: {
        "t-9": { id: "t-9", project_id: project.id, title: "Refactor billing", cwd: "/app", active_run: null } as unknown as Thread,
      },
    });
  });

  await waitFor(() => expect(editor).not.toHaveAttribute("readonly"));
  expect(editor).toHaveValue("my draft");
  expect(screen.queryByText(/Refactor billing/)).toBeNull();
});

it("preserves a file drag claimed by a drop target alongside Code", async () => {
  await open();
  const { getByLabelText } = render(
    <div aria-label="Attachment target" onDragOver={event => event.preventDefault()} />,
  );
  const dataTransfer = { types: ["Files"], dropEffect: "copy" };
  expect(fireEvent.dragOver(getByLabelText("Attachment target"), { dataTransfer })).toBe(false);
  expect(dataTransfer.dropEffect).toBe("copy");
});

it("prevents external Finder file drops from navigating the webview while mounted", async () => {
  await open();
  const dragOver = new Event("dragover", { bubbles: true, cancelable: true });
  const dataTransfer = { types: ["Files"], dropEffect: "copy" };
  Object.defineProperty(dragOver, "dataTransfer", { value: dataTransfer });
  window.dispatchEvent(dragOver);
  expect(dragOver.defaultPrevented).toBe(true);
  expect(dataTransfer.dropEffect).toBe("none");

  const drop = new Event("drop", { bubbles: true, cancelable: true });
  Object.defineProperty(drop, "dataTransfer", { value: { types: ["Files"] } });
  window.dispatchEvent(drop);
  expect(drop.defaultPrevented).toBe(true);

  const nonFileDrop = new Event("drop", { bubbles: true, cancelable: true });
  Object.defineProperty(nonFileDrop, "dataTransfer", { value: { types: ["text/plain"] } });
  window.dispatchEvent(nonFileDrop);
  expect(nonFileDrop.defaultPrevented).toBe(false);
});

it("prunes orphaned sessions when a project is removed from the workspace", async () => {
  await open();
  fireEvent.change(screen.getByRole("textbox", { name: "a.ts" }), { target: { value: "unsaved" } });
  expect(pendingCodeChanges()).toHaveLength(1);
  act(() => {
    useWorkspace.setState({ projects: { data: [], loading: false, error: null } });
  });
  await waitFor(() => expect(pendingCodeChanges()).toHaveLength(0));
});

it("guards Cmd/Ctrl+O against macOS Ctrl+O, hidden workspace under Settings, and focused terminals", async () => {
  const originalPlatform = Object.getOwnPropertyDescriptor(Navigator.prototype, "platform");
  Object.defineProperty(navigator, "platform", { configurable: true, value: "MacIntel" });
  try {
    const { container } = await open();
    // Ctrl+O on macOS must NOT open the folder picker.
    fireEvent.keyDown(window, { key: "o", ctrlKey: true });
    expect(screen.queryByRole("dialog")).toBeNull();

    // Cmd+O while hidden behind Settings ([hidden] .code-workspace) must NOT open the picker.
    container.setAttribute("hidden", "");
    fireEvent.keyDown(window, { key: "o", metaKey: true });
    expect(screen.queryByRole("dialog")).toBeNull();
    container.removeAttribute("hidden");

    // Cmd+O while focused inside .code-pty must NOT open the picker.
    const termHost = document.createElement("div");
    termHost.className = "code-pty";
    const termBtn = document.createElement("button");
    termHost.append(termBtn);
    container.append(termHost);
    termBtn.focus();
    fireEvent.keyDown(termBtn, { key: "o", metaKey: true });
    expect(screen.queryByRole("dialog")).toBeNull();
    termHost.remove();

    // Normal Cmd+O opens the folder picker dialog.
    fireEvent.keyDown(window, { key: "o", metaKey: true });
    expect(await screen.findByRole("dialog")).toBeVisible();
  } finally {
    if (originalPlatform) Object.defineProperty(Navigator.prototype, "platform", originalPlatform);
  }
});

it("uses cached codeRoots on mount and passive SSE refreshes, sending refresh=true only on explicit refresh without spamming files/content", async () => {
  const stopRefresh = startDataRefresh();
  try {
    await open();
    // Initial mount uses soft/cached read (3 args, no refresh=true).
    expect(api.codeRoots).toHaveBeenCalledTimes(1);
    expect(api.codeRoots).toHaveBeenLastCalledWith(project.id, undefined, expect.any(AbortSignal));

    const readsAfterOpen = api.read.mock.calls.length;
    const diffsAfterOpen = api.diff.mock.calls.length;

    // Passive explorer SSE event triggers soft refresh (no refresh=true) and does NOT spam files/content or git gutter diffs.
    act(() => { dataChanged(`explorer:${project.id}`); });
    await waitFor(() => expect(api.codeRoots).toHaveBeenCalledTimes(2));
    expect(api.codeRoots).toHaveBeenLastCalledWith(project.id, undefined, expect.any(AbortSignal));
    await act(async () => {});
    expect(api.read).toHaveBeenCalledTimes(readsAfterOpen);
    expect(api.diff).toHaveBeenCalledTimes(diffsAfterOpen);

    // Explicit Refresh checkout passes refresh=true and rechecks open files.
    fireEvent.click(screen.getByRole("button", { name: "Refresh checkout" }));
    await waitFor(() => expect(api.codeRoots).toHaveBeenCalledTimes(3));
    expect(api.codeRoots).toHaveBeenLastCalledWith(project.id, undefined, expect.any(AbortSignal), true);
    await waitFor(() => expect(api.read).toHaveBeenCalledTimes(readsAfterOpen + 1));

    // A follow-up passive SSE broadcast after explicit refresh returns to soft read (no infinite loop, no extra files/content).
    act(() => { dataChanged(`explorer:${project.id}`); });
    await waitFor(() => expect(api.codeRoots).toHaveBeenCalledTimes(4));
    expect(api.codeRoots).toHaveBeenLastCalledWith(project.id, undefined, expect.any(AbortSignal));
    await act(async () => {});
    expect(api.read).toHaveBeenCalledTimes(readsAfterOpen + 1);
  } finally {
    stopRefresh();
  }
});

it("does not abort an in-flight hard refresh on passive SSE and coalesces into one trailing cached read", async () => {
  const stopRefresh = startDataRefresh();
  try {
    await open();
    expect(api.codeRoots).toHaveBeenCalledTimes(1);

    let hardSignal: AbortSignal | undefined;
    let resolveHard!: (value: { project_id: string; git: boolean; worktrees: ExplorerWorktree[] }) => void;
    api.codeRoots.mockImplementationOnce((_pid: string, _repo: string | undefined, signal?: AbortSignal) => {
      hardSignal = signal;
      return new Promise((resolve, reject) => {
        signal?.addEventListener("abort", () => reject(Object.assign(new Error("Aborted"), { name: "AbortError" })), { once: true });
        resolveHard = resolve;
      });
    });

    // Explicit Refresh starts a hard codeRoots(..., true) request.
    fireEvent.click(screen.getByRole("button", { name: "Refresh checkout" }));
    expect(api.codeRoots).toHaveBeenCalledTimes(2);
    expect(api.codeRoots).toHaveBeenLastCalledWith(project.id, undefined, expect.any(AbortSignal), true);

    // Passive explorer SSE bursts arrive while the hard refresh is still in flight.
    vi.useFakeTimers();
    try {
      act(() => { dataChanged(`explorer:${project.id}`); });
      await act(async () => { await vi.advanceTimersByTimeAsync(240); });
      act(() => { dataChanged(`explorer:${project.id}`); });
      await act(async () => { await vi.advanceTimersByTimeAsync(240); });
    } finally {
      vi.useRealTimers();
    }

    // The hard refresh must NOT be aborted or re-sent with refresh=true!
    expect(hardSignal?.aborted).toBe(false);
    expect(api.codeRoots).toHaveBeenCalledTimes(2);

    // Resolving the hard refresh runs exactly ONE trailing cached (3-arg, refresh=false) read.
    await act(async () => {
      resolveHard({ project_id: project.id, git: true, worktrees: [main] });
    });
    await waitFor(() => expect(api.codeRoots).toHaveBeenCalledTimes(3));
    expect(api.codeRoots).toHaveBeenLastCalledWith(project.id, undefined, expect.any(AbortSignal));
  } finally {
    stopRefresh();
  }
});
