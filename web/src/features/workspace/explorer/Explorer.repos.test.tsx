import { act, configure, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { dataChanged } from "../../../api/shell";
import "../../../app/routeScreens.test-support";
import { App } from "../../../app/App";
import { createReposMock } from "../../../../mock/repos";
import { startDataRefresh } from "../../../lib/dataRefresh";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { fileTabId, useUi } from "../../../product/state/ui";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { installMockFetch } from "../../../test-support";
import { FILE_MENTION_REPO_TYPE, FILE_MENTION_TYPE } from "../../../product/composer/skillMention";
import { FILE_MOVE_TYPE } from "./fileDragModel";
import { chooseRepo, setReposApi, type RepoRow, type ThreadRepo } from "../../repos";
import type { ExplorerFileAction } from "../../../generated/ExplorerFileAction";
import { useExplorer } from "./store";

// F70 (#1058): the left explorer browses the open multi-repository thread's chosen repository through the thread's own
// file tree route (`?repo_id=`); a thread in one repository keeps exactly the explorer it had, with no chooser and no
// such read. The repository also governs the file tab: a file opens as its repository's tab, which names it. The primary
// repository's tab is still the thread's own for reads, writes and failures and only names the repository; another
// repository's tab reads and writes with its `repo_id`.
const THREAD = "t-done";
const PRIMARY = "p-app";
const OTHER = "orbyn-planner";

const treeOf = () => screen.getByRole("tree", { name: "Projects, worktrees and files" });
/** A row is named by what it holds: its name, then a change, a status or a button. A string matches its start. */
const named = (name: string | RegExp) => (typeof name === "string" ? new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`) : name);
const maybeRow = (name: string | RegExp) => within(treeOf()).queryByRole("treeitem", { name: named(name) });
const findRow = (name: string | RegExp) => screen.findByRole("treeitem", { name: named(name) });

const checkoutRepo = (repoId: string, name: string, trusted = true): ThreadRepo => ({ repo_id: repoId, name, branch: "orbyn/1058", added: 0, deleted: 0, trusted, files: [] });
const projectRepo = (id: string, name: string, primary: boolean, trusted = true): RepoRow => ({ id, name, path: `~/Github/${name}`, is_git: true, trusted, branch: "main", branches: ["main"], has_remote: false, primary, clone: null });

/** The two repositories of the mock's multi-repository thread, as the project lists them. */
function twoRepositories(options: { secondaryTrusted?: boolean } = {}) {
  const secondaryTrusted = options.secondaryTrusted ?? true;
  setReposApi(createReposMock({
    threads: { [THREAD]: [checkoutRepo(PRIMARY, "orbyn-engineering"), checkoutRepo(OTHER, "orbyn-planner", secondaryTrusted)] },
    repositories: [projectRepo(PRIMARY, "orbyn-engineering", true), projectRepo(OTHER, "orbyn-planner", false, secondaryTrusted)],
  }));
}

/**
 * What each repository's tree holds: names no project worktree has, so the rows below a checkout row can only come from
 * the thread's file tree route. The primary repository's tree also has a folder, to read one level deeper with its id.
 */
const INITIAL_FILES: Record<"primary" | "other", string[]> = {
  primary: ["main.ts", "checkout/app.ts", "README.md"],
  other: ["planner.ts", "plans/plan.md"],
};

/** One folder level of a repository's tree, as the service's file list route answers it (folders first, then names). */
function levelOf(files: readonly string[], path: string) {
  const base = path ? `${path}/` : "";
  const seen = new Map<string, { name: string; path: string; is_dir: boolean; size: number; ignored: boolean }>();
  for (const file of files) {
    if (!file.startsWith(base)) continue;
    const [first, ...rest] = file.slice(base.length).split("/");
    if (!first) continue;
    const entry = seen.get(first) ?? { name: first, path: `${base}${first}`, is_dir: false, size: 10, ignored: false };
    if (rest.length > 0) entry.is_dir = true;
    seen.set(first, entry);
  }
  return [...seen.values()].sort((a, b) => Number(b.is_dir) - Number(a.is_dir) || a.name.localeCompare(b.name));
}

interface RecordedMutate {
  url: string;
  repoId: string | null;
  action: ExplorerFileAction;
}

/** Serves every thread's file tree route and mutates, recording each request. Everything else is the app's mock API. */
function serveTrees(options: { trackWrites?: true }): { reads: string[]; writes: RecordedMutate[] };
function serveTrees(): string[];
function serveTrees(options: { trackWrites?: boolean } = {}) {
  const real = fetch;
  const reads: string[] = [];
  const writes: RecordedMutate[] = [];
  const files: Record<"primary" | "other", string[]> = {
    primary: [...INITIAL_FILES.primary],
    other: [...INITIAL_FILES.other],
  };
  const applyAction = (bucket: "primary" | "other", action: ExplorerFileAction) => {
    const list = files[bucket];
    if (action.action === "create_file") {
      if (!list.includes(action.path)) list.push(action.path);
    } else if (action.action === "create_directory") {
      const marker = `${action.path}/.keep`;
      if (!list.includes(marker)) list.push(marker);
    } else if (action.action === "delete") {
      files[bucket] = list.filter((entry) => entry !== action.path && !entry.startsWith(`${action.path}/`));
    } else if (action.action === "move") {
      files[bucket] = list.map((entry) => {
        if (entry === action.path) return action.destination;
        if (entry.startsWith(`${action.path}/`)) return `${action.destination}${entry.slice(action.path.length)}`;
        return entry;
      });
    }
  };
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    if (method === "GET" && /^\/api\/threads\/[^/?]+\/files\?/.test(url)) {
      reads.push(url);
      const query = new URL(url, "http://x").searchParams;
      const bucket = query.get("repo_id") === null ? "primary" : "other";
      return new Response(JSON.stringify(levelOf(files[bucket], query.get("path") ?? "")), { status: 200 });
    }
    if (options.trackWrites && method === "POST" && /^\/api\/threads\/[^/?]+\/files\/mutate(\?|$)/.test(url)) {
      const query = new URL(url, "http://x").searchParams;
      const repoId = query.get("repo_id");
      const action = JSON.parse(String(init?.body)) as ExplorerFileAction;
      writes.push({ url, repoId, action });
      applyAction(repoId === null ? "primary" : "other", action);
      return new Response(null, { status: 204 });
    }
    return real(input, init);
  }));
  return options.trackWrites ? { reads, writes } : reads;
}

/** The tree reads of the thread under test: the dev mock's own multi-repository thread is read too. */
const threadReads = (reads: string[]) => reads.filter((url) => url.startsWith(`/api/threads/${THREAD}/`));

// Whole-App renders that wait for the tree reads: at the file's top, so the first test gets the longer timeout too.
vi.setConfig({ testTimeout: 30_000 });
configure({ asyncUtilTimeout: 8000 });

beforeEach(() => {
  chooseRepo(THREAD, null);
  useExplorer.getState().reset();
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  installMockFetch();
  useUi.setState({ projectFolders: true, panelOpen: false, panelTab: null, panelTabOrder: ["diff", "browser", "activity", "side", "tools"], panelTabsClosed: ["diff", "browser", "activity", "side", "tools"], layouts: {}, leftBarView: "files", explorerOpen: {}, sidebarWidth: 224 });
  useUi.getState().setPrefs({ welcomeDone: true });
  window.location.hash = `#/threads/${THREAD}`;
});

afterEach(() => {
  setReposApi(null);
  vi.restoreAllMocks();
});

/** The explorer's own repository chip, not the thread header's: they share one choice, so the left bar's is here. */
const sidebar = () => screen.getByRole("navigation", { name: "Workspace" });
const chooser = () => within(sidebar()).getByRole("button", { name: /^Repository:/ });

it("offers the repository chooser, opens the primary repository's tree, and sends no repo_id for it", async () => {
  twoRepositories();
  const reads = serveTrees();
  render(<App />);

  // One chip naming the repository the checkout row shows; the primary is the one until the person picks another.
  expect(await within(await screen.findByRole("navigation", { name: "Workspace" })).findByRole("button", { name: "Repository: orbyn-engineering" })).toBeVisible();
  const checkout = await findRow(/^orbyn\/1058/);
  expect(checkout).toHaveAttribute("aria-expanded", "true");
  expect(within(checkout).getByRole("img", { name: "This thread’s repository" })).toBeInTheDocument();
  // Its root is read through the thread's file tree route, with no repo_id: the primary repository.
  expect(await findRow(/^main\.ts/)).toBeInTheDocument();
  // At least one: a loaded box can add a second read before the first poll, and the first read's URL is what is asserted.
  await waitFor(() => expect(threadReads(reads).length).toBeGreaterThan(0));
  const asked = new URL(threadReads(reads)[0]!, "http://x");
  expect(asked.pathname).toBe(`/api/threads/${THREAD}/files`);
  expect(asked.searchParams.get("path")).toBe("");
  expect(asked.searchParams.has("repo_id")).toBe(false);
  expect(threadReads(reads).every((url) => !url.includes("repo_id="))).toBe(true);
});

it("switching loads the other repository's tree with repo_id, and each file opens as its repository's tab", async () => {
  const user = userEvent.setup();
  twoRepositories();
  const reads = serveTrees();
  render(<App />);
  await findRow(/^main\.ts/);

  await waitFor(() => expect(chooser()).toHaveAccessibleName("Repository: orbyn-engineering"));
  await user.click(chooser());
  await user.click(await screen.findByRole("menuitem", { name: "orbyn-planner" }));

  // The other repository's tree replaces the checkout row's: its own files, none of the primary's.
  expect(await findRow(/^planner\.ts/)).toBeInTheDocument();
  expect(maybeRow(/^main\.ts/)).toBeNull();
  expect(threadReads(reads).some((url) => url.includes(`repo_id=${OTHER}`) && url.includes("path="))).toBe(true);
  const other = new URL(threadReads(reads).find((url) => url.includes(`repo_id=${OTHER}`))!, "http://x");
  expect(other.pathname).toBe(`/api/threads/${THREAD}/files`);
  expect(other.searchParams.get("repo_id")).toBe(OTHER);
  expect(other.searchParams.get("path")).toBe("");

  // A folder of that repository is one level deeper, with the same repo_id ...
  await user.click(await findRow(/^plans/));
  await waitFor(() => expect(threadReads(reads).some((url) => url.includes("path=plans") && url.includes(`repo_id=${OTHER}`))).toBe(true));
  // ... and its file opens as the thread's tab of that repository.
  await user.click(await findRow(/^plan\.md/));
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "thread", path: "plans/plan.md", repoId: OTHER }));

  // The primary repository's own file opens as the thread's own tab, which names the repository: its read, write and
  // failure paths stay the thread's own, and its chip and Copy path say `<name>/<path>` rather than the task folder's.
  await waitFor(() => expect(chooser()).toHaveAccessibleName("Repository: orbyn-planner"));
  await user.click(chooser());
  await user.click(await screen.findByRole("menuitem", { name: "orbyn-engineering" }));
  await user.click(await findRow(/^main\.ts/));
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "thread", path: "main.ts", repoId: PRIMARY, primary: true }));
});

it("carries another repository's identity when its file is dragged or added, and the primary's file is only a move", async () => {
  const user = userEvent.setup();
  twoRepositories();
  serveTrees();
  render(<App />);

  // The primary repository's checkout row is the thread's own: its file moves with a repo-relative path, and is not a mention here.
  const primary = await findRow(/^main\.ts/);
  const primaryDrag = vi.fn();
  fireEvent.dragStart(primary, { dataTransfer: { setData: primaryDrag } });
  expect(primary).toHaveAttribute("draggable");
  expect(primaryDrag).toHaveBeenCalledTimes(1);
  expect(primaryDrag).toHaveBeenCalledWith(FILE_MOVE_TYPE, JSON.stringify({ path: "main.ts", kind: "file" }));
  expect(primaryDrag.mock.calls.some(([type]) => type === FILE_MENTION_TYPE)).toBe(false);

  // The other repository's file carries its client-only id and name for mentions, plus its repo-relative move payload.
  await waitFor(() => expect(chooser()).toHaveAccessibleName("Repository: orbyn-engineering"));
  await user.click(chooser());
  await user.click(await screen.findByRole("menuitem", { name: "orbyn-planner" }));
  const foreign = await findRow(/^planner\.ts/);
  const setData = vi.fn();
  fireEvent.dragStart(foreign, { dataTransfer: { setData } });
  expect(setData).toHaveBeenCalledWith(FILE_MENTION_TYPE, "planner.ts");
  expect(setData).toHaveBeenCalledWith(FILE_MENTION_REPO_TYPE, JSON.stringify({ repoId: OTHER, repoName: "orbyn-planner" }));
  expect(setData).toHaveBeenCalledWith(FILE_MOVE_TYPE, JSON.stringify({ path: "planner.ts", kind: "file" }));

  // Its own row menu adds it to the open thread's message as that repository's file.
  await user.pointer({ keys: "[MouseRight]", target: foreign });
  const menu = await screen.findByRole("menu", { name: "File actions" });
  expect(within(menu).queryByRole("menuitem", { name: /Add to this thread/ })).toBeInTheDocument();
  await user.click(within(menu).getByRole("menuitem", { name: /Add to this thread/ }));
  expect(useComposerChips.getState().chips[THREAD]?.[0]).toMatchObject({
    kind: "file",
    path: "planner.ts",
    repoId: OTHER,
    repoName: "orbyn-planner",
  });

  // Put the shared repository choice back to the primary for the tests after this one.
  await waitFor(() => expect(chooser()).toHaveAccessibleName("Repository: orbyn-planner"));
  await user.click(chooser());
  await user.click(await screen.findByRole("menuitem", { name: "orbyn-engineering" }));
});

it("an ordinary thread draws no chooser and asks for no repository tree", async () => {
  // No thread repositories: the service's 404, as an ordinary thread answers.
  setReposApi(createReposMock({ threads: {} }));
  const reads = serveTrees();
  render(<App />);

  // The project's worktree explorer, exactly as today.
  expect(await screen.findByText("README.md")).toBeInTheDocument();
  await waitFor(() => expect((fetch as unknown as ReturnType<typeof vi.fn>).mock.calls.some((call) => String(call[0]).includes("/worktrees"))).toBe(true));
  expect(within(screen.getByRole("navigation", { name: "Workspace" })).queryByRole("button", { name: /^Repository:/ })).toBeNull();
  expect(screen.queryByRole("img", { name: "This thread’s repository" })).toBeNull();
  expect(reads).toEqual([]);
});

it("a thread in one repository keeps today's explorer: no chooser and no repository tree read", async () => {
  setReposApi(createReposMock({ threads: { [THREAD]: [checkoutRepo(PRIMARY, "orbyn-engineering")] } }));
  const reads = serveTrees();
  render(<App />);

  expect(await screen.findByText("README.md")).toBeInTheDocument();
  expect(within(screen.getByRole("navigation", { name: "Workspace" })).queryByRole("button", { name: /^Repository:/ })).toBeNull();
  expect(reads).toEqual([]);
});

it("switching from a multi-repository thread to an ordinary one draws no chooser, no checkout row and reads no repository tree", async () => {
  const user = userEvent.setup();
  twoRepositories();
  const reads = serveTrees();
  render(<App />);
  expect(await findRow(/^main\.ts/)).toBeInTheDocument();

  await user.click(await findRow("Tool call states"));
  await waitFor(() => expect(window.location.hash).toBe("#/threads/t-tools"));
  // Nothing of the multi-repository thread's list is drawn for the ordinary one ...
  expect(within(sidebar()).queryByRole("button", { name: /^Repository:/ })).toBeNull();
  expect(screen.queryByRole("img", { name: "This thread’s repository" })).toBeNull();
  expect(await findRow(/^README\.md/)).toBeInTheDocument();
  // ... and a real pause shows the old list never reached the new thread's tree read.
  await new Promise((done) => setTimeout(done, 300));
  expect(reads.filter((url) => url.includes("/api/threads/t-tools/files"))).toEqual([]);
});

it("reads the thread's repository tree again on re-entry", async () => {
  const user = userEvent.setup();
  twoRepositories();
  const reads = serveTrees();
  render(<App />);
  await findRow(/^main\.ts/);
  await waitFor(() => expect(threadReads(reads).length).toBeGreaterThan(0));

  await user.click(await findRow("Tool call states"));
  await waitFor(() => expect(window.location.hash).toBe("#/threads/t-tools"));

  const before = threadReads(reads).length;
  await user.click(await findRow("Explain how the event log resumes"));
  await waitFor(() => expect(window.location.hash).toBe(`#/threads/${THREAD}`));

  expect(await findRow(/^main\.ts/)).toBeInTheDocument();
  await waitFor(() => expect(threadReads(reads).length).toBeGreaterThan(before));
});

it("reads the thread's repository tree again when the project's files change", async () => {
  const stop = startDataRefresh();
  twoRepositories();
  const reads = serveTrees();
  render(<App />);
  await findRow(/^main\.ts/);
  await waitFor(() => expect(threadReads(reads).length).toBeGreaterThan(0));

  const settled = threadReads(reads).length;
  act(() => dataChanged("explorer:p-app"));
  await waitFor(() => expect(threadReads(reads).length).toBeGreaterThan(settled));
  stop();
});

it("reads the thread's repositories again when its Changes do, so one added to the running thread can be picked", async () => {
  const user = userEvent.setup();
  const mock = createReposMock({
    threads: { [THREAD]: [checkoutRepo(PRIMARY, "orbyn-engineering"), checkoutRepo(OTHER, "orbyn-planner")] },
    repositories: [projectRepo(PRIMARY, "orbyn-engineering", true), projectRepo(OTHER, "orbyn-planner", false), projectRepo("orbyn-docs", "orbyn-docs", false)],
  });
  setReposApi(mock);
  serveTrees();
  render(<App />);
  await waitFor(() => expect(chooser()).toHaveAccessibleName("Repository: orbyn-engineering"));

  await act(async () => {
    await mock.addThreadRepo(THREAD, "orbyn-docs");
    useThreadLogs.getState().touchDiff(THREAD);
  });
  await user.click(chooser());
  expect(await screen.findByRole("menuitem", { name: "orbyn-docs" })).toBeInTheDocument();
});

it("mutates the primary repository with repo-relative paths and no repo_id", async () => {
  const user = userEvent.setup();
  twoRepositories();
  const reads = serveTrees({ trackWrites: true });
  render(<App />);
  await findRow(/^main\.ts/);

  // Create at primary root: repo-relative path (no repoName prefix) and no repo_id query parameter.
  await user.click(within(sidebar()).getByRole("button", { name: "New" }));
  await user.click(within(await screen.findByRole("menu", { name: "New" })).getByRole("menuitem", { name: "New file" }));
  const createField = await screen.findByRole("textbox", { name: "New file name" });
  await user.type(createField, "created.ts{Enter}");
  await waitFor(() => expect(reads.writes).toHaveLength(1));
  expect(reads.writes[0]).toEqual({ url: `/api/threads/${THREAD}/files/mutate`, repoId: null, action: { action: "create_file", path: "created.ts" } });
  expect(await findRow(/^created\.ts/)).toBeInTheDocument();

  // Rename (F2) in primary: no repoName prefix, no repo_id.
  const mainRow = await findRow(/^main\.ts/);
  mainRow.focus();
  await user.keyboard("{F2}");
  const renameField = await screen.findByRole("textbox", { name: "Rename main.ts" });
  await user.clear(renameField);
  await user.type(renameField, "entry.ts{Enter}");
  await waitFor(() => expect(reads.writes).toHaveLength(2));
  expect(reads.writes[1]).toEqual({ url: `/api/threads/${THREAD}/files/mutate`, repoId: null, action: { action: "move", path: "main.ts", destination: "entry.ts" } });
  expect(await findRow(/^entry\.ts/)).toBeInTheDocument();

  // Drag-move inside primary: move entry.ts into checkout/, then delete it.
  const data = { dropEffect: "none", setData: vi.fn(), setDragImage: vi.fn() };
  fireEvent.dragStart(await findRow(/^entry\.ts/), { dataTransfer: data });
  fireEvent.dragOver(await findRow("checkout"), { dataTransfer: data });
  fireEvent.drop(await findRow("checkout"), { dataTransfer: data });
  await waitFor(() => expect(reads.writes).toHaveLength(3));
  expect(reads.writes[2]).toEqual({ url: `/api/threads/${THREAD}/files/mutate`, repoId: null, action: { action: "move", path: "entry.ts", destination: "checkout/entry.ts" } });

  const movedRow = await findRow(/^entry\.ts/);
  movedRow.focus();
  await user.keyboard("{Delete}");
  const dialog = await screen.findByRole("dialog", { name: "Delete entry.ts?" });
  await user.click(within(dialog).getByRole("button", { name: "Delete entry.ts" }));
  await waitFor(() => expect(reads.writes).toHaveLength(4));
  expect(reads.writes[3]).toEqual({ url: `/api/threads/${THREAD}/files/mutate`, repoId: null, action: { action: "delete", path: "checkout/entry.ts" } });
  await waitFor(() => expect(maybeRow(/^entry\.ts/)).toBeNull());
});

it("mutates a secondary repository with its repo_id and repo-relative paths", async () => {
  const user = userEvent.setup();
  twoRepositories();
  const reads = serveTrees({ trackWrites: true });
  render(<App />);
  await findRow(/^main\.ts/);

  await waitFor(() => expect(chooser()).toHaveAccessibleName("Repository: orbyn-engineering"));
  await user.click(chooser());
  await user.click(await screen.findByRole("menuitem", { name: "orbyn-planner" }));
  await findRow(/^planner\.ts/);

  // Create at secondary root via header New: sends ?repo_id=orbyn-planner and repo-relative path.
  await user.click(within(sidebar()).getByRole("button", { name: "New" }));
  await user.click(within(await screen.findByRole("menu", { name: "New" })).getByRole("menuitem", { name: "New file" }));
  const createField = await screen.findByRole("textbox", { name: "New file name" });
  await user.type(createField, "draft.md{Enter}");
  await waitFor(() => expect(reads.writes).toHaveLength(1));
  expect(reads.writes[0]).toEqual({
    url: `/api/threads/${THREAD}/files/mutate?repo_id=${OTHER}`,
    repoId: OTHER,
    action: { action: "create_file", path: "draft.md" },
  });
  expect(await findRow(/^draft\.md/)).toBeInTheDocument();
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "thread", path: "draft.md", repoId: OTHER }));

  // Rename (F2) inside secondary: sends ?repo_id=orbyn-planner and retargets the open secondary tab.
  const draftRow = await findRow(/^draft\.md/);
  draftRow.focus();
  await user.keyboard("{F2}");
  const renameField = await screen.findByRole("textbox", { name: "Rename draft.md" });
  await user.clear(renameField);
  await user.type(renameField, "notes.md{Enter}");
  await waitFor(() => expect(reads.writes).toHaveLength(2));
  expect(reads.writes[1]).toEqual({
    url: `/api/threads/${THREAD}/files/mutate?repo_id=${OTHER}`,
    repoId: OTHER,
    action: { action: "move", path: "draft.md", destination: "notes.md" },
  });
  await waitFor(() => expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "thread", path: "notes.md", repoId: OTHER })));

  // Drag-move inside secondary onto folder `plans`: sends ?repo_id=orbyn-planner.
  const data = { dropEffect: "none", setData: vi.fn(), setDragImage: vi.fn() };
  fireEvent.dragStart(await findRow(/^notes\.md/), { dataTransfer: data });
  fireEvent.dragOver(await findRow("plans"), { dataTransfer: data });
  fireEvent.drop(await findRow("plans"), { dataTransfer: data });
  await waitFor(() => expect(reads.writes).toHaveLength(3));
  expect(reads.writes[2]).toEqual({
    url: `/api/threads/${THREAD}/files/mutate?repo_id=${OTHER}`,
    repoId: OTHER,
    action: { action: "move", path: "notes.md", destination: "plans/notes.md" },
  });

  // Delete inside secondary: sends ?repo_id=orbyn-planner.
  const movedRow = await findRow(/^notes\.md/);
  movedRow.focus();
  await user.keyboard("{Delete}");
  const dialog = await screen.findByRole("dialog", { name: "Delete notes.md?" });
  await user.click(within(dialog).getByRole("button", { name: "Delete notes.md" }));
  await waitFor(() => expect(reads.writes).toHaveLength(4));
  expect(reads.writes[3]).toEqual({
    url: `/api/threads/${THREAD}/files/mutate?repo_id=${OTHER}`,
    repoId: OTHER,
    action: { action: "delete", path: "plans/notes.md" },
  });
  await waitFor(() => expect(maybeRow(/^notes\.md/)).toBeNull());

  // Dragging a secondary file onto another worktree row of the project sends no mutate request.
  // The project's other worktree row: the fixture has no "feat/x", so asking for one only timed out into a fallback.
  const otherWorktree = await findRow("approval-timeout");
  const cross = { dropEffect: "none", setData: vi.fn(), setDragImage: vi.fn() };
  fireEvent.dragStart(await findRow(/^planner\.ts/), { dataTransfer: cross });
  fireEvent.dragOver(otherWorktree, { dataTransfer: cross });
  expect(otherWorktree).not.toHaveClass("x2r-drop");
  fireEvent.drop(otherWorktree, { dataTransfer: cross });
  expect(reads.writes).toHaveLength(4);
});

it("offers no file mutations on an untrusted secondary repository", async () => {
  const user = userEvent.setup();
  twoRepositories({ secondaryTrusted: false });
  const reads = serveTrees({ trackWrites: true });
  render(<App />);
  await findRow(/^main\.ts/);

  await waitFor(() => expect(chooser()).toHaveAccessibleName("Repository: orbyn-engineering"));
  await user.click(chooser());
  await user.click(await screen.findByRole("menuitem", { name: /orbyn-planner/ }));
  const foreign = await findRow(/^planner\.ts/);

  expect(within(sidebar()).queryByRole("button", { name: "New" })).toBeNull();
  await user.pointer({ keys: "[MouseRight]", target: foreign });
  const menu = await screen.findByRole("menu", { name: "File actions" });
  expect(within(menu).queryByRole("menuitem", { name: /^Rename/ })).toBeNull();
  expect(within(menu).queryByRole("menuitem", { name: /^Delete/ })).toBeNull();
  await user.keyboard("{Escape}");

  const setData = vi.fn();
  fireEvent.dragStart(foreign, { dataTransfer: { setData } });
  expect(setData.mock.calls.some(([type]) => type === FILE_MOVE_TYPE)).toBe(false);
  expect(reads.writes).toHaveLength(0);
});
