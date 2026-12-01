import { configure, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import "../../../app/routeScreens.test-support";
import { App } from "../../../app/App";
import * as personKey from "../../../api/personKey";
import type { ExplorerFileAction } from "../../../generated/ExplorerFileAction";
import type { ExplorerTree } from "../../../generated/ExplorerTree";
import type { ExplorerEntry } from "../../../generated/ExplorerEntry";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { fileTabId, useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { useExplorer } from "./store";

// Whole-App renders that wait for tree reads: a busy machine can take longer than a default findBy.
vi.setConfig({ testTimeout: 30_000 });
configure({ asyncUtilTimeout: 6000 });

const treeOf = () => screen.getByRole("tree", { name: "Projects, worktrees and files" });
const sidebar = () => screen.getByRole("navigation", { name: "Workspace" });
const named = (name: string | RegExp) => (typeof name === "string" ? new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`) : name);
const row = (name: string | RegExp) => within(treeOf()).getByRole("treeitem", { name: named(name) });
const maybeRow = (name: string | RegExp) => within(treeOf()).queryByRole("treeitem", { name: named(name) });
const findRow = (name: string | RegExp) => screen.findByRole("treeitem", { name: named(name) });
const tabIdOf = (path: string) => fileTabId({ kind: "explorer", projectId: "p-app", worktreeId: "p-app-main", path });
const threadTabIdOf = (path: string) => fileTabId({ kind: "thread", path });

const entry = (name: string, path: string, kind: ExplorerEntry["kind"] = "file"): ExplorerEntry => ({
  name,
  path,
  kind,
  size: kind === "directory" ? null : 10,
  ignored: false,
  change: null,
  has_changes: false,
});

const sorted = (entries: readonly ExplorerEntry[]): ExplorerEntry[] =>
  [...entries].sort((a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind === "directory" ? -1 : 1));

/** Records the file mutations the page sends, and lets one test change what a level or an open file reads. */
function serveOps(options: {
  onWrite?: (action: ExplorerFileAction) => Response | undefined;
  tree?: (path: string, tree: ExplorerTree) => ExplorerTree;
  content?: (path: string) => Response | undefined;
} = {}) {
  const writes: ExplorerFileAction[] = [];
  const real = fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    if (method === "POST" && url.endsWith("/files/mutate")) {
      const action = JSON.parse(String(init?.body)) as ExplorerFileAction;
      writes.push(action);
      return options.onWrite?.(action) ?? new Response(null, { status: 204 });
    }
    if (method === "GET" && url.includes("/tree?")) {
      const response = await real(input, init);
      if (!response.ok) return response;
      const body = (await response.json()) as ExplorerTree;
      const path = new URL(url, "http://x").searchParams.get("path") ?? "";
      return new Response(JSON.stringify(options.tree?.(path, body) ?? body), { status: 200 });
    }
    if (method === "GET" && url.includes("/files/content?")) {
      const path = new URL(url, "http://x").searchParams.get("path") ?? "";
      const refused = options.content?.(path);
      if (refused) return refused;
    }
    return real(input, init);
  }));
  return writes;
}

beforeEach(() => {
  useExplorer.getState().reset();
  installMockFetch();
  useUi.setState({ projectFolders: true, panelOpen: false, panelTab: null, panelTabOrder: ["diff", "browser", "activity", "side", "tools"], panelTabsClosed: ["diff", "browser", "activity", "side", "tools"], layouts: {}, leftBarView: "files", explorerOpen: {}, sidebarWidth: 224 });
  useComposerChips.setState({ chips: {} });
  useUi.getState().setPrefs({ welcomeDone: true });
  window.location.hash = "#/threads/t-done";
});

afterEach(() => {
  configure({ asyncUtilTimeout: 1000 });
  vi.restoreAllMocks();
});

it("offers New, Rename and Delete on the thread's own file, folder and worktree, and none on another worktree", async () => {
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");

  // The thread's own file: the file menu keeps its items and puts Delete… last, apart.
  await user.pointer({ keys: "[MouseRight]", target: row(/^README\.md/) });
  const file = await screen.findByRole("menu", { name: "File actions" });
  const fileItems = within(file).getAllByRole("menuitem").map((item) => item.textContent);
  expect(fileItems).toContain("RenameF2");
  expect(fileItems.at(-1)).toBe("Delete…");
  await user.keyboard("{Escape}");

  // A folder of the thread's own checkout: New file, New folder, Rename, Delete…, then the copies.
  await user.pointer({ keys: "[MouseRight]", target: row("src") });
  const folder = await screen.findByRole("menu", { name: "Folder actions" });
  expect(within(folder).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
    "New file",
    "New folder",
    "RenameF2",
    "Delete…",
    "Copy path",
    "Copy relative path",
  ]);
  await user.keyboard("{Escape}");

  // The thread's own worktree row creates at its root.
  await user.pointer({ keys: "[MouseRight]", target: row("main") });
  const worktree = await screen.findByRole("menu", { name: "Worktree actions" });
  expect(within(worktree).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["New file", "New folder", "New thread here", "Copy path"]);
  await user.keyboard("{Escape}");

  // Another worktree is read-only: none of the new controls.
  await user.click(row("approval-timeout"));
  await waitFor(() => expect(within(treeOf()).getAllByRole("treeitem", { name: /^README\.md/ })).toHaveLength(2));
  await user.pointer({ keys: "[MouseRight]", target: row("approval-timeout") });
  const otherWorktree = await screen.findByRole("menu", { name: "Worktree actions" });
  expect(within(otherWorktree).queryByRole("menuitem", { name: /^New file/ })).toBeNull();
  expect(within(otherWorktree).queryByRole("menuitem", { name: /^New folder/ })).toBeNull();
  expect(within(otherWorktree).queryByRole("menuitem", { name: /^Rename/ })).toBeNull();
  expect(within(otherWorktree).queryByRole("menuitem", { name: /^Delete/ })).toBeNull();
  await user.keyboard("{Escape}");

  await user.pointer({ keys: "[MouseRight]", target: within(treeOf()).getAllByRole("treeitem", { name: /^README\.md/ }).at(-1)! });
  const otherFile = await screen.findByRole("menu", { name: "File actions" });
  expect(within(otherFile).queryByRole("menuitem", { name: /^Rename/ })).toBeNull();
  expect(within(otherFile).queryByRole("menuitem", { name: /^Delete/ })).toBeNull();
});

it("creates a file in the folder first, unfolds it, sends its path, focuses the row and opens the thread's tab", async () => {
  let created = false;
  const writes = serveOps({
    tree: (path, tree) => {
      if (path === "docs" && created) return { ...tree, entries: sorted([...tree.entries, entry("notes.md", "docs/notes.md")]), total: tree.total + 1 };
      return tree;
    },
    onWrite: (action) => {
      if (action.action === "create_file") created = true;
      return undefined;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");

  await user.pointer({ keys: "[MouseRight]", target: row("docs") });
  await user.click(within(await screen.findByRole("menu", { name: "Folder actions" })).getByRole("menuitem", { name: "New file" }));
  const field = await screen.findByRole("textbox", { name: "New file name" });
  expect(row("docs")).toHaveAttribute("aria-expanded", "true");
  // The field is the first row inside the folder, before its entries or its loading row.
  expect(row("docs").nextElementSibling).toContainElement(field);
  await user.type(field, "notes.md");
  await user.keyboard("{Enter}");

  await waitFor(() => expect(writes).toEqual([{ action: "create_file", path: "docs/notes.md" }]));
  const createdRow = await findRow(/^notes\.md/);
  await waitFor(() => expect(createdRow).toHaveFocus());
  expect(createdRow).toHaveAttribute("aria-selected", "true");
  expect(useUi.getState().panelTab).toBe(threadTabIdOf("docs/notes.md"));
  expect(await screen.findByRole("tab", { name: "notes.md", selected: true })).toBeInTheDocument();
  expect(screen.queryByRole("textbox", { name: "New file name" })).toBeNull();
});

it("creates a folder at the worktree root and shows it empty, and Escape leaves nothing behind", async () => {
  let created = false;
  const writes = serveOps({
    tree: (path, tree) => {
      if (path === "" && created) return { ...tree, entries: sorted([...tree.entries, entry("newfolder", "newfolder", "directory")]), total: tree.total + 1 };
      return tree;
    },
    onWrite: (action) => {
      if (action.action === "create_directory") created = true;
      return undefined;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");

  // The header's + creates at the top of the open thread's worktree.
  await user.click(within(sidebar()).getByRole("button", { name: "New" }));
  await user.click(within(await screen.findByRole("menu", { name: "New" })).getByRole("menuitem", { name: "New folder" }));
  const field = await screen.findByRole("textbox", { name: "New folder name" });
  await user.type(field, "newfolder");
  await user.keyboard("{Enter}");
  await waitFor(() => expect(writes).toEqual([{ action: "create_directory", path: "newfolder" }]));
  expect(await screen.findByText("This folder is empty.")).toBeInTheDocument();
  expect(row("newfolder")).toHaveAttribute("aria-expanded", "true");

  // Escape closes a New field and sends nothing, putting focus back on the folder it was in.
  await user.click(within(sidebar()).getByRole("button", { name: "New" }));
  await user.click(within(await screen.findByRole("menu", { name: "New" })).getByRole("menuitem", { name: "New file" }));
  const left = await screen.findByRole("textbox", { name: "New file name" });
  await user.type(left, "never.md");
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("textbox", { name: "New file name" })).toBeNull();
  expect(writes).toHaveLength(1);
  await waitFor(() => expect(row("newfolder")).toHaveFocus());
});

it("renames with F2, selects the name before the extension, sends a move and makes the open tab follow", async () => {
  let renamed = false;
  const writes = serveOps({
    tree: (path, tree) => {
      if (path === "" && renamed) {
        return {
          ...tree,
          entries: sorted(tree.entries.map((one) => (one.path === "README.md" ? { ...one, name: "session.md", path: "session.md" } : one))),
        };
      }
      return tree;
    },
    onWrite: (action) => {
      if (action.action === "move") renamed = true;
      return undefined;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  const readme = await findRow(/^README\.md/);
  await user.click(readme);
  await screen.findByRole("tab", { name: "README.md", selected: true });

  readme.focus();
  await user.keyboard("{F2}");
  const field = await screen.findByRole("textbox", { name: "Rename README.md" });
  expect(field).toHaveValue("README.md");
  expect(field).toHaveProperty("selectionStart", 0);
  expect(field).toHaveProperty("selectionEnd", 6);
  await user.keyboard("session");
  expect(field).toHaveValue("session.md");
  await user.keyboard("{Enter}");

  await waitFor(() => expect(writes).toEqual([{ action: "move", path: "README.md", destination: "session.md" }]));
  expect(await findRow(/^session\.md/)).toHaveFocus();
  const next = tabIdOf("session.md");
  await waitFor(() => expect(useUi.getState().panelTab).toBe(next));
  expect(useUi.getState().panelTabOrder).toContain(next);
  expect(useUi.getState().panelTabOrder).not.toContain(tabIdOf("README.md"));
  expect(await screen.findByRole("tab", { name: "session.md", selected: true })).toBeInTheDocument();
  expect(screen.queryByRole("textbox", { name: "Rename README.md" })).toBeNull();
});

it("closes a rename with no move when the name is unchanged or empty", async () => {
  const writes = serveOps();
  const user = userEvent.setup();
  render(<App />);
  const readme = await findRow(/^README\.md/);
  readme.focus();
  await user.keyboard("{F2}");
  await screen.findByRole("textbox", { name: "Rename README.md" });
  await user.keyboard("{Enter}");
  expect(screen.queryByRole("textbox", { name: "Rename README.md" })).toBeNull();
  await waitFor(() => expect(readme).toHaveFocus());

  await user.keyboard("{F2}");
  const again = await screen.findByRole("textbox", { name: "Rename README.md" });
  await user.clear(again);
  await user.keyboard("{Enter}");
  expect(screen.queryByRole("textbox", { name: "Rename README.md" })).toBeNull();
  expect(writes).toHaveLength(0);
});

it("deletes a file from the exact confirm, with Cancel focused, and leaves its open tab saying the file is gone", async () => {
  let deleted = false;
  const writes = serveOps({
    tree: (path, tree) => (path === "" && deleted ? { ...tree, entries: tree.entries.filter((one) => one.path !== "README.md") } : tree),
    onWrite: (action) => {
      if (action.action === "delete") deleted = true;
      return undefined;
    },
    content: (path) => (path === "README.md" && deleted ? new Response(JSON.stringify({ code: "not_found", message: "file not found" }), { status: 404 }) : undefined),
  });
  const user = userEvent.setup();
  render(<App />);
  const readme = await findRow(/^README\.md/);
  await user.click(readme);
  await screen.findByRole("tab", { name: "README.md", selected: true });
  readme.focus();
  await user.keyboard("{Delete}");

  const dialog = await screen.findByRole("dialog", { name: "Delete README.md?" });
  expect(within(dialog).getByText("It is removed from disk, not moved to the Trash. This can’t be undone.")).toBeInTheDocument();
  expect(within(dialog).getByText("Where")).toBeInTheDocument();
  expect(within(dialog).getByText("Open in")).toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.click(within(dialog).getByRole("button", { name: "Delete README.md" }));

  await waitFor(() => expect(writes).toEqual([{ action: "delete", path: "README.md" }]));
  await waitFor(() => expect(maybeRow(/^README\.md/)).toBeNull());
  expect(await screen.findByText("This file isn't in this checkout.")).toBeInTheDocument();
  // The tab stays open; no Undo toast is offered.
  expect(screen.getByRole("tab", { name: "README.md" })).toBeInTheDocument();
  expect(screen.queryByText(/Undo/)).toBeNull();
});

it("refuses a non-empty folder without a confirm, counting the level it reads first", async () => {
  const writes = serveOps({
    tree: (path, tree) => {
      if (path === "") return { ...tree, entries: sorted([...tree.entries, entry("web", "web", "directory")]), total: tree.total + 1 };
      if (path === "web") return { ...tree, entries: Array.from({ length: 14 }, (_, at) => entry(`page-${at}.md`, `web/page-${at}.md`)), total: 14 };
      return tree;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.pointer({ keys: "[MouseRight]", target: await findRow("web") });
  await user.click(within(await screen.findByRole("menu", { name: "Folder actions" })).getByRole("menuitem", { name: "Delete…" }));

  const dialog = await screen.findByRole("dialog", { name: "web can’t be deleted" });
  expect(within(dialog).getByText("It holds 14 items. Only empty folders can be deleted.")).toBeInTheDocument();
  expect(within(dialog).getAllByRole("button").map((button) => button.textContent)).toEqual(["OK"]);
  expect(within(dialog).queryByRole("button", { name: /^Delete/ })).toBeNull();
  expect(writes).toHaveLength(0);
});

it("keeps the field open with the service's sentence verbatim, one alert line and a red ring", async () => {
  const writes = serveOps({
    onWrite: () => new Response(JSON.stringify({ code: "outside", message: "That path is outside this worktree." }), { status: 400 }),
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(within(sidebar()).getByRole("button", { name: "New" }));
  await user.click(within(await screen.findByRole("menu", { name: "New" })).getByRole("menuitem", { name: "New file" }));
  const field = await screen.findByRole("textbox", { name: "New file name" });
  await user.type(field, "escape.txt");
  await user.keyboard("{Enter}");

  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("That path is outside this worktree.");
  expect(alert.textContent).toBe("That path is outside this worktree.");
  expect(field).toHaveValue("escape.txt");
  expect(field).not.toBeDisabled();
  expect(field).toHaveAttribute("aria-invalid", "true");
  expect(writes).toHaveLength(1);
});

it("keeps a delete confirm open with the service's own sentence when the delete is refused", async () => {
  const writes = serveOps({
    onWrite: () => new Response(JSON.stringify({ code: "active_session", message: "This worktree has an active session." }), { status: 409 }),
  });
  const user = userEvent.setup();
  render(<App />);
  const readme = await findRow(/^README\.md/);
  readme.focus();
  await user.keyboard("{Delete}");
  const dialog = await screen.findByRole("dialog", { name: "Delete README.md?" });
  await user.click(within(dialog).getByRole("button", { name: "Delete README.md" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("This worktree has an active session.");
  expect(screen.getByRole("dialog", { name: "Delete README.md?" })).toBeInTheDocument();
  expect(writes).toHaveLength(1);
});

it("shows no create, rename or delete controls without the person key", async () => {
  vi.spyOn(personKey, "canSendPersonKey").mockReturnValue(false);
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");

  expect(within(sidebar()).queryByRole("button", { name: "New" })).toBeNull();
  await user.pointer({ keys: "[MouseRight]", target: row(/^README\.md/) });
  const file = await screen.findByRole("menu", { name: "File actions" });
  expect(within(file).queryByRole("menuitem", { name: /^Rename/ })).toBeNull();
  expect(within(file).queryByRole("menuitem", { name: /^Delete/ })).toBeNull();
  await user.keyboard("{Escape}");

  await user.pointer({ keys: "[MouseRight]", target: row("src") });
  const folder = await screen.findByRole("menu", { name: "Folder actions" });
  expect(within(folder).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Copy path", "Copy relative path"]);

  const readme = row(/^README\.md/);
  readme.focus();
  await user.keyboard("{F2}");
  expect(screen.queryByRole("textbox", { name: /^Rename/ })).toBeNull();
  await user.keyboard("{Delete}");
  expect(screen.queryByRole("dialog")).toBeNull();
});
