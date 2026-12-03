import { act, configure, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import "../../../app/routeScreens.test-support";
import { App } from "../../../app/App";
import * as personKey from "../../../api/personKey";
import type { ExplorerFileAction } from "../../../generated/ExplorerFileAction";
import type { ExplorerTree } from "../../../generated/ExplorerTree";
import type { ExplorerEntry } from "../../../generated/ExplorerEntry";
import { FILE_MENTION_TYPE } from "../../../product/composer/skillMention";
import { fileTabId, useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { FILE_MOVE_TYPE } from "./fileDragModel";
import { useExplorer } from "./store";

// Whole-App renders that wait for tree reads: a busy machine can take longer than a default findBy.
vi.setConfig({ testTimeout: 30_000 });
configure({ asyncUtilTimeout: 6000 });

const treeOf = () => screen.getByRole("tree", { name: "Projects, worktrees and files" });
const named = (name: string | RegExp) => (typeof name === "string" ? new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`) : name);
const row = (name: string | RegExp) => within(treeOf()).getByRole("treeitem", { name: named(name) });
const findRow = (name: string | RegExp) => screen.findByRole("treeitem", { name: named(name) });
const tabIdOf = (path: string) => fileTabId({ kind: "explorer", projectId: "p-app", worktreeId: "p-app-main", path });
const threadTabIdOf = (path: string) => fileTabId({ kind: "thread", path });
const rowByKey = (key: string) => treeOf().querySelector<HTMLElement>(`[data-key="${key}"]`);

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

/** One drag's data transfer: jsdom has no DragEvent/DataTransfer, so the tests hold exactly what the handlers read. */
function transfer() {
  const data = new Map<string, string>();
  return {
    dropEffect: "none",
    effectAllowed: "all",
    files: [] as File[],
    items: [] as DataTransferItem[],
    types: [] as string[],
    setData(type: string, value: string) {
      data.set(type, value);
      if (!this.types.includes(type)) this.types.push(type);
    },
    getData: (type: string) => data.get(type) ?? "",
    setDragImage: vi.fn(),
  };
}

/** The text an open editor reads, with its own line ending; the field holds it with line feeds. */
const FILE_TEXT = "# A file\r\n\r\nIts text stays open.\r\n";
const FILE_LF = FILE_TEXT.replace(/\r\n/g, "\n");

/** Records the file mutations the page sends, and lets one test change what a level reads or what a file holds. */
function serveOps(options: {
  onWrite?: (action: ExplorerFileAction) => Response | Promise<Response> | undefined;
  tree?: (path: string, tree: ExplorerTree) => ExplorerTree;
  /** The text a path holds; the default text when absent. */
  file?: (path: string) => string | undefined;
} = {}) {
  const writes: ExplorerFileAction[] = [];
  const real = fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    if (method === "POST" && url.endsWith("/files/mutate")) {
      const action = JSON.parse(String(init?.body)) as ExplorerFileAction;
      writes.push(action);
      const answer = await options.onWrite?.(action);
      return answer ?? new Response(null, { status: 204 });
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
      const content = options.file?.(path) ?? FILE_TEXT;
      return new Response(JSON.stringify({ path, content, revision: `rev-${path}`, size: content.length, binary: false, truncated: false }), { status: 200 });
    }
    if (method === "PUT" && url.includes("/files/content")) {
      const body = JSON.parse(String(init?.body)) as { path: string; content: string };
      return new Response(JSON.stringify({ path: body.path, content: body.content, revision: `rev-saved-${body.path}`, size: body.content.length, binary: false, truncated: false }), { status: 200 });
    }
    return real(input, init);
  }));
  return writes;
}

beforeEach(() => {
  useExplorer.getState().reset();
  installMockFetch();
  useUi.setState({ projectFolders: true, panelOpen: false, panelTab: null, panelTabOrder: ["diff", "browser", "activity", "side", "tools"], panelTabsClosed: ["diff", "browser", "activity", "side", "tools"], layouts: {}, leftBarView: "files", explorerOpen: {}, sidebarWidth: 224 });
  useUi.getState().setPrefs({ welcomeDone: true });
  window.location.hash = "#/threads/t-done";
});

afterEach(() => {
  configure({ asyncUtilTimeout: 1000 });
  vi.restoreAllMocks();
});

it("drags a file onto a folder row and sends exactly one move to the whole new path", async () => {
  let moved = false;
  const writes = serveOps({
    onWrite: (action) => {
      if (action.action === "move") moved = true;
      return undefined;
    },
    tree: (path, tree) => {
      if (!moved) return tree;
      if (path === "") return { ...tree, entries: tree.entries.filter((one) => one.path !== "README.md") };
      if (path === "docs") return { ...tree, entries: sorted([...tree.entries, entry("README.md", "docs/README.md")]) };
      return tree;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("docs"));
  await screen.findByText("guide.md");

  const source = row(/^README\.md/);
  const target = row("docs");
  const data = transfer();
  fireEvent.dragStart(source, { dataTransfer: data });
  fireEvent.dragOver(target, { dataTransfer: data });
  expect(target).toHaveClass("x2r-drop");
  fireEvent.drop(target, { dataTransfer: data });

  await waitFor(() => expect(writes).toEqual([{ action: "move", path: "README.md", destination: "docs/README.md" }]));
  // The row now lives under docs: its own key says so, and it holds the focus.
  await waitFor(() => expect(document.activeElement).toHaveAttribute("data-key", "f:p-app:p-app-main:docs/README.md"));
  expect(row("docs")).toHaveAttribute("aria-expanded", "true");
  expect(await screen.findByText("guide.md")).toBeInTheDocument();
});

it("drags a file onto the current worktree row and moves it to the root", async () => {
  let moved = false;
  const writes = serveOps({
    onWrite: () => {
      moved = true;
      return undefined;
    },
    tree: (path, tree) => {
      if (!moved) return tree;
      if (path === "") return { ...tree, entries: sorted([...tree.entries, entry("guide.md", "guide.md")]) };
      if (path === "docs") return { ...tree, entries: tree.entries.filter((one) => one.path !== "docs/guide.md") };
      return tree;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("docs"));
  await screen.findByText("guide.md");

  const data = transfer();
  fireEvent.dragStart(await findRow(/^guide\.md/), { dataTransfer: data });
  const target = row("main");
  fireEvent.dragOver(target, { dataTransfer: data });
  expect(target).toHaveClass("x2r-drop");
  fireEvent.drop(target, { dataTransfer: data });

  await waitFor(() => expect(writes).toEqual([{ action: "move", path: "docs/guide.md", destination: "guide.md" }]));
  await waitFor(() => expect(document.activeElement).toHaveAttribute("data-key", "f:p-app:p-app-main:guide.md"));
});

it("changes nothing for the same folder, a file row, another worktree, or a folder over itself", async () => {
  const writes = serveOps();
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("docs"));
  await screen.findByText("guide.md");

  // The file's own folder: it is already there.
  let data = transfer();
  fireEvent.dragStart(row(/^guide\.md/), { dataTransfer: data });
  fireEvent.dragOver(row("docs"), { dataTransfer: data });
  expect(row("docs")).not.toHaveClass("x2r-drop");
  fireEvent.drop(row("docs"), { dataTransfer: data });

  // A file row is never a folder to move into.
  data = transfer();
  fireEvent.dragStart(row(/^README\.md/), { dataTransfer: data });
  fireEvent.dragOver(row("Cargo.toml"), { dataTransfer: data });
  expect(row("Cargo.toml")).not.toHaveClass("x2r-drop");
  fireEvent.drop(row("Cargo.toml"), { dataTransfer: data });

  // Another worktree of the project is not the open thread's checkout.
  data = transfer();
  fireEvent.dragStart(row(/^README\.md/), { dataTransfer: data });
  fireEvent.dragOver(row("approval-timeout"), { dataTransfer: data });
  expect(row("approval-timeout")).not.toHaveClass("x2r-drop");
  fireEvent.drop(row("approval-timeout"), { dataTransfer: data });

  // A folder cannot be moved into itself.
  data = transfer();
  fireEvent.dragStart(row("docs"), { dataTransfer: data });
  fireEvent.dragOver(row("docs"), { dataTransfer: data });
  expect(row("docs")).not.toHaveClass("x2r-drop");
  fireEvent.drop(row("docs"), { dataTransfer: data });

  expect(writes).toEqual([]);
});

it("makes a folder draggable, and a folder over its own parent sends nothing", async () => {
  const writes = serveOps();
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("src"));
  const auth = await findRow("auth");
  expect(auth).toHaveAttribute("draggable", "true");

  const data = transfer();
  fireEvent.dragStart(auth, { dataTransfer: data });
  expect(JSON.parse(data.getData(FILE_MOVE_TYPE))).toEqual({ path: "src/auth", kind: "folder" });
  fireEvent.dragOver(row("src"), { dataTransfer: data });
  expect(row("src")).not.toHaveClass("x2r-drop");
  fireEvent.drop(row("src"), { dataTransfer: data });

  expect(writes).toEqual([]);
});

it("cancels on Escape before the drop and sends nothing", async () => {
  const writes = serveOps();
  render(<App />);
  await screen.findByText("README.md");

  const data = transfer();
  fireEvent.dragStart(row(/^README\.md/), { dataTransfer: data });
  const target = row("docs");
  fireEvent.dragOver(target, { dataTransfer: data });
  expect(target).toHaveClass("x2r-drop");

  fireEvent.keyDown(window, { key: "Escape" });
  expect(target).not.toHaveClass("x2r-drop");
  fireEvent.drop(target, { dataTransfer: data });

  expect(writes).toEqual([]);
});

it("shows the service's refusal sentence verbatim in a toast and moves nothing", async () => {
  const refusal = "A folder cannot move inside itself, and this folder is too large to move here.";
  const writes = serveOps({
    onWrite: () => new Response(JSON.stringify({ code: "invalid_destination", message: refusal }), { status: 400 }),
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("docs"));
  await screen.findByText("guide.md");

  const data = transfer();
  fireEvent.dragStart(row(/^README\.md/), { dataTransfer: data });
  fireEvent.dragOver(row("docs"), { dataTransfer: data });
  fireEvent.drop(row("docs"), { dataTransfer: data });

  expect(await screen.findByText(`Couldn’t move it. ${refusal}`)).toBeInTheDocument();
  expect(writes).toHaveLength(1);
  expect(rowByKey("f:p-app:p-app-main:README.md")).not.toBeNull();
  expect(rowByKey("f:p-app:p-app-main:docs/README.md")).toBeNull();
  await waitFor(() => expect(rowByKey("f:p-app:p-app-main:README.md")).not.toHaveClass("x2r-moving"));
});

it("moves the open tab with the file and keeps it the shown tab, with its unsaved text and scroll", async () => {
  // README.md opens the markdown preview; Cargo.toml is a plain text file, so it opens in the editor whose session and
  // scroll follow the move.
  let moved = false;
  const writes = serveOps({
    onWrite: () => {
      moved = true;
      return undefined;
    },
    tree: (path, tree) => {
      if (!moved) return tree;
      if (path === "") return { ...tree, entries: tree.entries.filter((one) => one.path !== "Cargo.toml") };
      if (path === "docs") return { ...tree, entries: sorted([...tree.entries, entry("Cargo.toml", "docs/Cargo.toml")]) };
      return tree;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("docs"));
  await screen.findByText("guide.md");
  await user.click(row(/^Cargo\.toml/));
  const editor = await screen.findByRole("textbox", { name: "Edit Cargo.toml" });
  // The file keeps its CRLF ending on disk; the editor holds its text with line feeds, as a text field does.
  expect(editor).toHaveValue(FILE_LF);
  await user.type(editor, " // unsaved");
  const typed = (editor as HTMLTextAreaElement).value;
  expect(typed).toBe(`${FILE_LF} // unsaved`);
  editor.scrollTop = 320;
  fireEvent.scroll(editor);

  const oldId = tabIdOf("Cargo.toml");
  const at = useUi.getState().panelTabOrder.indexOf(oldId);
  expect(at).toBeGreaterThan(-1);

  const data = transfer();
  fireEvent.dragStart(row(/^Cargo\.toml/), { dataTransfer: data });
  fireEvent.dragOver(row("docs"), { dataTransfer: data });
  fireEvent.drop(row("docs"), { dataTransfer: data });

  const nextId = tabIdOf("docs/Cargo.toml");
  await waitFor(() => expect(useUi.getState().panelTab).toBe(nextId));
  expect(useUi.getState().panelTabOrder.indexOf(nextId)).toBe(at);
  expect(useUi.getState().panelTabOrder).not.toContain(oldId);
  // The unsaved text still marks the tab dirty, as it did before the move.
  expect(await screen.findByRole("tab", { name: /^Cargo\.toml/, selected: true })).toBeInTheDocument();
  const nextEditor = await screen.findByRole("textbox", { name: "Edit docs/Cargo.toml" });
  // The new tab takes the old session: the unsaved text and the place it was scrolled to, not a fresh read.
  await waitFor(() => expect(nextEditor).toHaveValue(typed));
  await waitFor(() => expect(nextEditor.scrollTop).toBe(320));
  expect(writes).toEqual([{ action: "move", path: "Cargo.toml", destination: "docs/Cargo.toml" }]);
});

it("ignores a second drag while the request is out, and dims the row", async () => {
  let moved = false;
  let release!: (response: Response) => void;
  const held = new Promise<Response>((resolve) => {
    release = resolve;
  });
  const writes = serveOps({
    onWrite: () => {
      moved = true;
      return held;
    },
    tree: (path, tree) => {
      if (!moved) return tree;
      if (path === "") return { ...tree, entries: tree.entries.filter((one) => one.path !== "README.md") };
      if (path === "docs") return { ...tree, entries: sorted([...tree.entries, entry("README.md", "docs/README.md")]) };
      return tree;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("docs"));
  await screen.findByText("guide.md");

  const data = transfer();
  fireEvent.dragStart(row(/^README\.md/), { dataTransfer: data });
  fireEvent.dragOver(row("docs"), { dataTransfer: data });
  fireEvent.drop(row("docs"), { dataTransfer: data });
  await waitFor(() => expect(writes).toHaveLength(1));
  const source = rowByKey("f:p-app:p-app-main:README.md");
  await waitFor(() => expect(source).toHaveClass("x2r-moving"));

  const second = transfer();
  fireEvent.dragStart(row("Cargo.toml"), { dataTransfer: second });
  expect(second.getData(FILE_MOVE_TYPE)).toBe("");
  fireEvent.dragOver(row("docs"), { dataTransfer: second });
  fireEvent.drop(row("docs"), { dataTransfer: second });
  expect(writes).toHaveLength(1);

  await act(async () => {
    release(new Response(null, { status: 204 }));
  });
  await waitFor(() => expect(document.activeElement).toHaveAttribute("data-key", "f:p-app:p-app-main:docs/README.md"));
  expect(writes).toHaveLength(1);
});

it("keeps the mention drag's payload on a file row that can also move", async () => {
  serveOps();
  render(<App />);
  await screen.findByText("README.md");

  const data = transfer();
  const source = row(/^README\.md/);
  fireEvent.dragStart(source, { dataTransfer: data });
  expect(data.getData(FILE_MENTION_TYPE)).toBe("README.md");
  expect(data.getData(FILE_MOVE_TYPE)).toBe(JSON.stringify({ path: "README.md", kind: "file" }));
  expect(data.types).toEqual(expect.arrayContaining([FILE_MENTION_TYPE, FILE_MOVE_TYPE]));
  fireEvent.dragEnd(source, { dataTransfer: data });
});

it("does not start a drag from a touch pointer", async () => {
  const writes = serveOps();
  render(<App />);
  await screen.findByText("README.md");

  const source = row(/^README\.md/);
  fireEvent.pointerDown(source, { pointerType: "touch" });
  const data = transfer();
  fireEvent.dragStart(source, { dataTransfer: data });
  expect(data.getData(FILE_MOVE_TYPE)).toBe("");
  expect(source).not.toHaveClass("x2r-moving");
  fireEvent.dragOver(row("docs"), { dataTransfer: data });
  expect(row("docs")).not.toHaveClass("x2r-drop");
  fireEvent.drop(row("docs"), { dataTransfer: data });
  expect(writes).toEqual([]);
});

it("sends a typed path from the rename field as one move, not a rename in the folder", async () => {
  let moved = false;
  const writes = serveOps({
    onWrite: () => {
      moved = true;
      return undefined;
    },
    tree: (path, tree) => {
      // The typed path is rooted at the checkout, not at the folder the file is in.
      if (path === "") return { ...tree, entries: sorted([...tree.entries.filter((one) => one.path !== "web"), entry("web", "web", "directory")]) };
      if (path === "web" && moved) return { ...tree, entries: sorted([...tree.entries, entry("redirect.ts", "web/redirect.ts")]) };
      return tree;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("web"));
  await user.click(row("docs"));
  await screen.findByText("guide.md");

  const guide = await findRow(/^guide\.md/);
  guide.focus();
  await user.keyboard("{F2}");
  const field = await screen.findByRole("textbox", { name: "Rename guide.md" });
  await user.clear(field);
  await user.type(field, "web/redirect.ts");
  await user.keyboard("{Enter}");

  await waitFor(() => expect(writes).toEqual([{ action: "move", path: "docs/guide.md", destination: "web/redirect.ts" }]));
  expect(screen.queryByRole("textbox", { name: "Rename guide.md" })).toBeNull();
  await waitFor(() => expect(document.activeElement).toHaveAttribute("data-key", "f:p-app:p-app-main:web/redirect.ts"));
});

it("starts no move and offers no field without the person key", async () => {
  vi.spyOn(personKey, "canSendPersonKey").mockReturnValue(false);
  const writes = serveOps();
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");

  expect(row("docs")).not.toHaveAttribute("draggable");
  const data = transfer();
  fireEvent.dragStart(row(/^README\.md/), { dataTransfer: data });
  expect(data.getData(FILE_MOVE_TYPE)).toBe("");
  fireEvent.dragOver(row("docs"), { dataTransfer: data });
  expect(row("docs")).not.toHaveClass("x2r-drop");
  fireEvent.drop(row("docs"), { dataTransfer: data });
  expect(writes).toEqual([]);

  const readme = row(/^README\.md/);
  readme.focus();
  await user.keyboard("{F2}");
  expect(screen.queryByRole("textbox", { name: /^Rename/ })).toBeNull();
});

it("unfolds the folder that received the item after the drop, selected and focused, and opens nothing while dragging", async () => {
  let moved = false;
  const writes = serveOps({
    onWrite: () => {
      moved = true;
      return undefined;
    },
    tree: (path, tree) => {
      if (!moved) return tree;
      if (path === "") return { ...tree, entries: tree.entries.filter((one) => one.path !== "README.md") };
      if (path === "docs") return { ...tree, entries: sorted([...tree.entries, entry("README.md", "docs/README.md")]) };
      return tree;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");

  // The file is open and shown before the drag; the folder that receives it is folded.
  await user.click(row(/^README\.md/));
  await screen.findByRole("tab", { name: "README.md", selected: true });
  const before = useUi.getState().panelTabOrder;
  const target = row("docs");
  expect(target).toHaveAttribute("aria-expanded", "false");
  expect(useUi.getState().explorerOpen["d:p-app:p-app-main:docs"]).toBeUndefined();

  const data = transfer();
  fireEvent.dragStart(rowByKey("f:p-app:p-app-main:README.md")!, { dataTransfer: data });
  fireEvent.dragOver(target, { dataTransfer: data });
  expect(target).toHaveClass("x2r-drop");
  // Nothing opens while the drag is out.
  expect(target).toHaveAttribute("aria-expanded", "false");
  expect(useUi.getState().explorerOpen["d:p-app:p-app-main:docs"]).toBeUndefined();
  expect(useUi.getState().panelTabOrder).toEqual(before);
  fireEvent.drop(target, { dataTransfer: data });

  const movedKey = "f:p-app:p-app-main:docs/README.md";
  await waitFor(() => expect(document.activeElement).toHaveAttribute("data-key", movedKey));
  // The drop rebuilt the rows: find the folder and the moved file again rather than comparing old elements.
  const folder = rowByKey("d:p-app:p-app-main:docs")!;
  const movedRow = rowByKey(movedKey)!;
  expect(movedRow).toHaveAttribute("aria-selected", "true");
  expect(folder).toHaveAttribute("aria-expanded", "true");
  // Drawn one level below the folder that received it, after it in the flat tree.
  expect(Number(movedRow.getAttribute("aria-level"))).toBe(Number(folder.getAttribute("aria-level")) + 1);
  expect(folder.compareDocumentPosition(movedRow) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(rowByKey("f:p-app:p-app-main:README.md")).toBeNull();
  expect(useUi.getState().panelTab).toBe(tabIdOf("docs/README.md"));
  expect(useUi.getState().panelTabOrder).toEqual(before.map((id) => (id === tabIdOf("README.md") ? tabIdOf("docs/README.md") : id)));
  expect(writes).toEqual([{ action: "move", path: "README.md", destination: "docs/README.md" }]);
});

it("shows the ring on the valid target under the pointer and loses it on leave and drop", async () => {
  const writes = serveOps();
  render(<App />);
  await screen.findByText("README.md");

  const target = row("docs");
  const data = transfer();
  fireEvent.dragStart(row(/^README\.md/), { dataTransfer: data });
  fireEvent.dragOver(target, { dataTransfer: data });
  expect(target).toHaveClass("x2r-drop");

  fireEvent.dragLeave(target);
  expect(target).not.toHaveClass("x2r-drop");

  fireEvent.dragOver(target, { dataTransfer: data });
  expect(target).toHaveClass("x2r-drop");
  fireEvent.drop(target, { dataTransfer: data });
  expect(target).not.toHaveClass("x2r-drop");

  await waitFor(() => expect(writes).toEqual([{ action: "move", path: "README.md", destination: "docs/README.md" }]));
  await waitFor(() => expect(rowByKey("f:p-app:p-app-main:README.md")).not.toHaveClass("x2r-moving"));
});

it("a folder move retargets every open tab under it", async () => {
  let moved = false;
  const writes = serveOps({
    onWrite: () => {
      moved = true;
      return undefined;
    },
    tree: (path, tree) => {
      if (!moved) return tree;
      if (path === "src") return { ...tree, entries: tree.entries.filter((one) => one.path !== "src/auth") };
      if (path === "docs") return { ...tree, entries: sorted([...tree.entries, entry("auth", "docs/auth", "directory")]) };
      return tree;
    },
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");
  await user.click(row("docs"));
  await user.click(await findRow(/^guide\.md/));
  await user.click(row("src"));
  await user.click(await findRow("auth"));
  await user.click(await findRow(/^redirect\.ts/));
  await user.click(await findRow(/^session\.ts/));
  act(() => useUi.getState().openFileTab({ kind: "thread", path: "src/auth/session.ts" }));

  const old = {
    redirect: tabIdOf("src/auth/redirect.ts"),
    session: tabIdOf("src/auth/session.ts"),
    thread: threadTabIdOf("src/auth/session.ts"),
  };
  const next = {
    redirect: tabIdOf("docs/auth/redirect.ts"),
    session: tabIdOf("docs/auth/session.ts"),
    thread: threadTabIdOf("docs/auth/session.ts"),
  };
  const before = useUi.getState().panelTabOrder;
  expect(before).toEqual(expect.arrayContaining([old.redirect, old.session, old.thread]));

  const data = transfer();
  fireEvent.dragStart(rowByKey("d:p-app:p-app-main:src/auth")!, { dataTransfer: data });
  fireEvent.dragOver(row("docs"), { dataTransfer: data });
  fireEvent.drop(row("docs"), { dataTransfer: data });

  await waitFor(() => expect(writes).toEqual([{ action: "move", path: "src/auth", destination: "docs/auth" }]));
  await waitFor(() => expect(useUi.getState().panelTab).toBe(next.thread));
  expect(useUi.getState().panelTabOrder).toEqual(before.map((id) => (id === old.redirect ? next.redirect : id === old.session ? next.session : id === old.thread ? next.thread : id)));
  expect(useUi.getState().panelTabOrder).not.toContain(old.redirect);
  expect(useUi.getState().panelTabOrder).not.toContain(old.session);
  expect(useUi.getState().panelTabOrder).not.toContain(old.thread);
});
