import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useStore } from "zustand";
import { CodeEditor } from "../CodeEditor";
import { sessionFor, type CodeSession } from "../session/codeSession";
import { ExplorerTool } from "./CodeTools";
import { useExplorerOpen } from "./useExplorerOpen";

const api = vi.hoisted(() => ({ tree: vi.fn(), read: vi.fn(), fileAction: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => api }));
let id = 0;
let session: CodeSession;
const file = (path: string) => ({ path, content: "original", revision: "base", read_only: false });
const row = (name: string) => screen.getByRole("button", { name });
const editor = (name: string) => screen.findByRole("textbox", { name });
const rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");

beforeEach(() => {
  // jsdom has no text layout. CodeMirror measures text ranges after focusing.
  if (!rects) Object.defineProperty(Range.prototype, "getClientRects", { configurable: true, value: () => [] });
  vi.resetAllMocks();
  session = sessionFor({ projectId: "focus" + ++id, worktreeId: "main", revision: "rev" });
  api.tree.mockResolvedValue({ truncated: true, total: 4, total_at_least: false, entries: ["a.txt", "b.txt"].map(path => ({ path, name: path, kind: "file" })) });
  api.read.mockImplementation(async (path: string) => file(path));
  api.fileAction.mockResolvedValue({});
});
afterEach(() => {
  cleanup();
  if (!rects) Reflect.deleteProperty(Range.prototype, "getClientRects");
});

function Host({ locked = false }: { locked?: boolean }) {
  const { request, openFile } = useExplorerOpen(session);
  const doc = useStore(session.store, s => s.docs.find(d => d.file.path === s.active));
  return <>
    <ExplorerTool session={session} locked={locked} openFile={openFile} reveal={() => {}} />
    {doc && <CodeEditor key={doc.file.path} session={session} doc={doc} locked={locked} focusRequest={request} onFocus={() => {}} />}
  </>;
}

async function mount() {
  const view = render(<Host />);
  await screen.findByRole("button", { name: "a.txt" });
  return view;
}

it("focuses the editable preview on click and refocuses an open file with Enter, keeping double-click pinning", async () => {
  const user = userEvent.setup();
  await mount();
  await user.click(row("a.txt"));
  const input = await editor("a.txt");
  await waitFor(() => expect(input).toHaveFocus());
  expect(input).toHaveAttribute("contenteditable", "true");
  expect(session.find("a.txt")?.pinned).toBe(false);
  row("a.txt").focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(input).toHaveFocus());
  fireEvent.doubleClick(row("a.txt"));
  await waitFor(() => expect(session.find("a.txt")?.pinned).toBe(true));
});

it("focuses the surviving read-only preview after Strict Mode repeats mount effects", async () => {
  const user = userEvent.setup();
  render(<StrictMode><Host locked /></StrictMode>);
  const file = await screen.findByRole("button", { name: "a.txt" });
  expect(screen.getByText("2 of 4 shown")).toBeVisible();
  file.focus();
  await user.keyboard("{Enter}");
  const input = await editor("a.txt");
  await waitFor(() => expect(input).toHaveFocus());
  expect(input).toHaveAttribute("contenteditable", "false");
});

function deferRead() {
  let resolve!: () => void;
  api.read.mockImplementationOnce(() => new Promise(done => { resolve = () => done(file("a.txt")); }));
  row("a.txt").focus();
  fireEvent.click(row("a.txt"));
  return async () => act(async () => resolve());
}

it("does not interrupt filter input or an open dialog during a slow read", async () => {
  const user = userEvent.setup();
  await mount();
  const finish = deferRead();
  const field = screen.getByLabelText("Filter this folder");
  await user.type(field, "abc");
  await finish();
  expect(await editor("a.txt")).not.toHaveFocus();
  expect(field).toHaveFocus();
  expect(field).toHaveValue("abc");
  const dialog = document.createElement("dialog");
  document.body.append(dialog);
  try {
    dialog.showModal();
    fireEvent.click(row("b.txt"));
    expect(await editor("b.txt")).not.toHaveFocus();
  } finally { dialog.remove(); }
});

it("ignores a superseded read and never replays focus on workspace restoration", async () => {
  const view = await mount();
  const finish = deferRead();
  row("b.txt").focus();
  fireEvent.click(row("b.txt"));
  const input = await editor("b.txt");
  await waitFor(() => expect(input).toHaveFocus());
  await finish();
  expect(input).toHaveFocus();
  expect(session.store.getState().active).toBe("b.txt");
  view.unmount();
  session.update("b.txt", { jump: { line: 1, column: 3, restored: true } });
  await mount();
  expect(await editor("b.txt")).not.toHaveFocus();
});

it("restores Explorer focus on inline Escape cancel and create_directory commit without stealing external blur focus", async () => {
  await mount();

  // F2 rename cancel via Escape restores focus to the tree row.
  const fileRow = row("a.txt");
  fileRow.focus();
  fireEvent.keyDown(fileRow, { key: "F2" });
  const renameInput = screen.getByLabelText("Rename a.txt");
  expect(renameInput).toHaveFocus();
  fireEvent.keyDown(renameInput, { key: "Escape" });
  await waitFor(() => expect(row("a.txt")).toHaveFocus());

  // Toolbar New file cancel via Escape restores focus to the invoking toolbar button.
  const newFileBtn = screen.getByRole("button", { name: "New file" });
  newFileBtn.focus();
  fireEvent.click(newFileBtn);
  const createFileInput = screen.getByLabelText("New file name");
  expect(createFileInput).toHaveFocus();
  fireEvent.keyDown(createFileInput, { key: "Escape" });
  await waitFor(() => expect(newFileBtn).toHaveFocus());

  // Toolbar New folder commit via Enter restores focus instead of dropping to body.
  api.tree.mockResolvedValue({
    truncated: false, total: 3, total_at_least: false,
    entries: [{ path: "utils", name: "utils", kind: "directory" }, { path: "a.txt", name: "a.txt", kind: "file" }, { path: "b.txt", name: "b.txt", kind: "file" }],
  });
  const newFolderBtn = screen.getByRole("button", { name: "New folder" });
  newFolderBtn.focus();
  fireEvent.click(newFolderBtn);
  const createFolderInput = screen.getByLabelText("New folder name");
  fireEvent.change(createFolderInput, { target: { value: "utils" } });
  fireEvent.keyDown(createFolderInput, { key: "Enter" });
  await waitFor(() => expect(api.fileAction).toHaveBeenCalledWith({ action: "create_directory", path: "utils" }));
  const folderRow = await screen.findByRole("button", { name: "utils" });
  await waitFor(() => expect(folderRow).toHaveFocus());

  // Renaming a folder via Enter restores Explorer focus to the renamed row instead of dropping to body.
  api.tree.mockResolvedValue({
    truncated: false, total: 3, total_at_least: false,
    entries: [{ path: "lib", name: "lib", kind: "directory" }, { path: "a.txt", name: "a.txt", kind: "file" }, { path: "b.txt", name: "b.txt", kind: "file" }],
  });
  fireEvent.keyDown(folderRow, { key: "F2" });
  const renameDirInput = screen.getByLabelText("Rename utils");
  fireEvent.change(renameDirInput, { target: { value: "lib" } });
  fireEvent.keyDown(renameDirInput, { key: "Enter" });
  await waitFor(() => expect(api.fileAction).toHaveBeenCalledWith({ action: "move", path: "utils", destination: "lib" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "lib" })).toHaveFocus());

  // Blurring inline rename into another input does not steal focus back to the row.
  const filterInput = screen.getByLabelText("Filter this folder");
  row("b.txt").focus();
  fireEvent.keyDown(row("b.txt"), { key: "F2" });
  const blurRenameInput = screen.getByLabelText("Rename b.txt");
  filterInput.focus();
  fireEvent.blur(blurRenameInput);
  await waitFor(() => expect(screen.queryByLabelText("Rename b.txt")).toBeNull());
  expect(filterInput).toHaveFocus();
});
