import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { ExplorerTool } from "./CodeTools";
import { remember } from "../session/codeRecovery";
import { rootKey, sessionFor } from "../session/codeSession";

const api = vi.hoisted(() => ({ tree: vi.fn(), read: vi.fn(), fileAction: vi.fn(), openOutside: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => api }));
let id = 0;

beforeEach(() => {
  vi.resetAllMocks();
  api.tree.mockImplementation(async (folder: string) => ({
    entries: folder ? [{ path: "src/b.ts", name: "b.ts", kind: "file" }] : [
      { path: "src", name: "src", kind: "directory" },
      { path: "a.ts", name: "a.ts", kind: "file" },
      { path: "link", name: "link", kind: "symlink" },
    ],
  }));
  api.read.mockImplementation(async (path: string) => ({ path, content: "saved", revision: "base" }));
  api.fileAction.mockResolvedValue({});
  api.openOutside.mockResolvedValue(undefined);
});

async function openExplorer(locked = false) {
  const session = sessionFor({ projectId: "p" + ++id, worktreeId: "main", revision: "rev" });
  render(<ExplorerTool session={session} reveal={vi.fn()} locked={locked} />);
  await screen.findByRole("button", { name: "a.ts" });
  return session;
}

const choose = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

async function submitInline(toolbarButton: "New file" | "New folder" | "Rename or move", inputValue: string) {
  choose(toolbarButton);
  const label = toolbarButton === "New file"
    ? /^New file name$/
    : toolbarButton === "New folder"
      ? /^New folder name$/
      : /^Rename /;
  const input = await screen.findByRole("textbox", { name: label });
  fireEvent.change(input, { target: { value: inputValue } });
  await act(async () => { fireEvent.keyDown(input, { key: "Enter" }); });
  return input;
}

async function requestDelete() {
  choose("Delete");
  const dialog = within(await screen.findByRole("dialog"));
  await act(async () => { fireEvent.click(dialog.getByRole("button", { name: "Delete" })); });
  return dialog;
}

it("loads only expanded folders and pins a newly created file in the selected checkout via inline input", async () => {
  const session = await openExplorer();
  expect(screen.queryByText("b.ts")).toBeNull();
  expect(screen.getByRole("button", { name: "link" })).toBeDisabled();
  choose("src");
  await screen.findByText("b.ts");
  await submitInline("New file", "c.ts");
  expect(api.fileAction).toHaveBeenCalledWith({ action: "create_file", path: "src/c.ts" });
  await waitFor(() => expect(session.find("src/c.ts")?.pinned).toBe(true));
});

it("moves the selected file via inline rename and updates its open tab to the destination", async () => {
  const session = await openExplorer();
  choose("a.ts");
  await waitFor(() => expect(session.find("a.ts")).toBeDefined());
  await submitInline("Rename or move", "src/new.ts");
  expect(api.fileAction).toHaveBeenCalledWith({ action: "move", path: "a.ts", destination: "src/new.ts" });
  await waitFor(() => expect(session.store.getState().active).toBe("src/new.ts"));
  expect(session.find("a.ts")).toBeUndefined();
});

it("preserves the requested folder name inline on failure for retry", async () => {
  await openExplorer();
  api.fileAction.mockRejectedValueOnce(new Error("Folder exists"));
  const input = await submitInline("New folder", "src");
  expect(await screen.findByRole("alert")).toHaveTextContent("Folder exists");
  expect(input).toHaveValue("src");
  fireEvent.change(input, { target: { value: "lib" } });
  await act(async () => { fireEvent.keyDown(input, { key: "Enter" }); });
  await waitFor(() => expect(screen.queryByLabelText("New folder name")).toBeNull());
  expect(api.fileAction).toHaveBeenLastCalledWith({ action: "create_directory", path: "lib" });
});

it("preserves dirty children when their folder is selected for deletion", async () => {
  const session = await openExplorer();
  await act(async () => { await session.open("src/b.ts"); session.update("src/b.ts", { text: "unsaved" }); });
  choose("src");
  const dialog = await requestDelete();
  expect(await dialog.findByRole("alert")).toHaveTextContent("Save or close the edited files first");
  expect(api.fileAction).not.toHaveBeenCalled();
  expect(session.find("src/b.ts")?.text).toBe("unsaved");
});

it.each(["Rename or move", "Delete"] as const)("blocks %s while a child draft restores, without blocking unrelated moves", async action => {
  const session = await openExplorer();
  const path = "src/b.ts";
  remember(rootKey(session.root), { active: path, tabs: [{ path, text: "unsaved", base: "base" }] });
  let release!: () => void;
  const held = new Promise<void>(resolve => { release = resolve; });
  api.read.mockImplementationOnce(async () => {
    await held;
    return { path, content: "saved", revision: "base" };
  });
  const recovery = session.restore();
  try {
    expect(api.read).toHaveBeenCalledWith(path, undefined, true);
    expect(session.find(path)).toBeUndefined();
    choose("src");
    if (action === "Delete") {
      const dialog = await requestDelete();
      expect(api.fileAction).not.toHaveBeenCalled();
      expect(dialog.getByRole("alert")).toHaveTextContent("Save or close the edited files first");
      fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    } else {
      const input = await submitInline("Rename or move", "lib");
      expect(api.fileAction).not.toHaveBeenCalled();
      expect(screen.getByRole("alert")).toHaveTextContent("Save or close the edited files first");
      fireEvent.keyDown(input, { key: "Escape" });
    }
    choose("a.ts");
    await submitInline("Rename or move", "a2.ts");
    expect(api.fileAction).toHaveBeenCalledWith({ action: "move", path: "a.ts", destination: "a2.ts" });
  } finally {
    await act(async () => { release(); await recovery; });
  }
  expect(session.find(path)?.text).toBe("unsaved");
});

it("blocks all mutations on a read-only checkout", async () => {
  await openExplorer(true);
  choose("src");
  await screen.findByText("b.ts");
  for (const name of ["New file", "New folder", "Rename or move", "Delete"]) {
    expect(screen.getByRole("button", { name })).toBeDisabled();
  }
  expect(api.fileAction).not.toHaveBeenCalled();
});

function transfer() {
  const values = new Map<string, string>();
  return {
    get types() { return [...values.keys()]; },
    setData(type: string, value: string) { values.set(type, value); },
    getData(type: string) { return values.get(type) ?? ""; },
  };
}
const row = (name: string) => screen.getByRole("button", { name });
function start(name: string) {
  const dataTransfer = transfer();
  fireEvent.dragStart(row(name), { dataTransfer });
  return dataTransfer;
}

it("moves one dragged file into a folder, unfolds it, and consumes the drag once", async () => {
  const session = await openExplorer();
  const dataTransfer = start("a.ts");
  expect(fireEvent.dragOver(row("src"), { dataTransfer })).toBe(false);
  await act(async () => { fireEvent.drop(row("src"), { dataTransfer }); });
  fireEvent.drop(row("src"), { dataTransfer });
  expect(api.fileAction).toHaveBeenCalledTimes(1);
  expect(api.fileAction).toHaveBeenCalledWith({ action: "move", path: "a.ts", destination: "src/a.ts" });
  expect(session.store.getState().expanded).toContain("src");
  expect(session.store.getState().active).toBe("src/a.ts");
});

it("moves a nested file to the checkout root and shows service refusals", async () => {
  await openExplorer();
  choose("src");
  await screen.findByText("b.ts");
  api.fileAction.mockRejectedValueOnce(new Error("The destination already exists."));
  fireEvent.drop(row("Checkout root"), { dataTransfer: start("b.ts") });
  expect(await screen.findByRole("alert")).toHaveTextContent("The destination already exists.");
  expect(api.fileAction).toHaveBeenCalledWith({ action: "move", path: "src/b.ts", destination: "b.ts" });
});

it("rejects foreign, cancelled, stale and same-parent drags", async () => {
  const session = await openExplorer();
  const foreign = transfer();
  foreign.setData("application/x-orbyn-checkout-move", "foreign");
  start("a.ts");
  fireEvent.drop(row("src"), { dataTransfer: foreign });
  const cancelled = start("a.ts");
  fireEvent.dragEnd(row("a.ts"), { dataTransfer: cancelled });
  fireEvent.drop(row("src"), { dataTransfer: cancelled });
  const stale = start("a.ts");
  await act(async () => { session.refresh(); });
  fireEvent.drop(row("src"), { dataTransfer: stale });
  fireEvent.drop(row("src"), { dataTransfer: start("src") });
  fireEvent.drop(row("Checkout root"), { dataTransfer: start("src") });
  expect(api.fileAction).not.toHaveBeenCalled();
});

it("checks unsaved edits again at drop time", async () => {
  const session = await openExplorer();
  const dataTransfer = start("a.ts");
  await act(async () => { await session.open("a.ts"); session.update("a.ts", { text: "draft" }); });
  fireEvent.drop(row("src"), { dataTransfer });
  expect(await screen.findByRole("alert")).toHaveTextContent("Save or close");
  expect(session.find("a.ts")?.text).toBe("draft");
  expect(api.fileAction).not.toHaveBeenCalled();
});

it("blocks drag moves while the checkout is locked", async () => {
  await openExplorer(true);
  expect(row("a.ts")).toHaveAttribute("draggable", "false");
  fireEvent.drop(row("src"), { dataTransfer: start("a.ts") });
  expect(api.fileAction).not.toHaveBeenCalled();
});

it("refuses to delete a nonempty directory before sending a mutation", async () => {
  await openExplorer();
  choose("src");
  choose("Delete");
  const dialog = await screen.findByRole("dialog", { name: "src can’t be deleted" });
  expect(dialog).toHaveTextContent("It holds 1 item. Only empty folders can be deleted.");
  choose("OK");
  expect(api.fileAction).not.toHaveBeenCalled();
});
