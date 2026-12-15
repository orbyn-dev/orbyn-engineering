import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { ExplorerTool } from "./CodeTools";
import { sessionFor } from "../session/codeSession";

const api = vi.hoisted(() => ({ tree: vi.fn(), read: vi.fn(), fileAction: vi.fn() }));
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
});

async function openExplorer(locked = false) {
  const session = sessionFor({ projectId: "p" + ++id, worktreeId: "main", revision: "rev" });
  render(<ExplorerTool session={session} reveal={vi.fn()} locked={locked} />);
  await screen.findByRole("button", { name: "a.ts" });
  return session;
}

const choose = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
async function request(name: string, path?: string) {
  choose(name);
  const dialog = within(await screen.findByRole("dialog"));
  if (path) fireEvent.change(dialog.getByLabelText("Path from checkout root"), { target: { value: path } });
  await act(async () => { fireEvent.click(dialog.getByRole("button", { name })); });
  return dialog;
}

it("loads only expanded folders and pins a newly created file in the selected checkout", async () => {
  const session = await openExplorer();
  expect(screen.queryByText("b.ts")).toBeNull();
  expect(screen.getByRole("button", { name: "link" })).toBeDisabled();
  choose("src");
  await screen.findByText("b.ts");
  await request("New file", "src/c.ts");
  expect(api.fileAction).toHaveBeenCalledWith({ action: "create_file", path: "src/c.ts" });
  await waitFor(() => expect(session.find("src/c.ts")?.pinned).toBe(true));
});

it("moves the selected file and opens its destination", async () => {
  const session = await openExplorer();
  choose("a.ts");
  await waitFor(() => expect(session.find("a.ts")).toBeDefined());
  await request("Rename or move", "src/new.ts");
  expect(api.fileAction).toHaveBeenCalledWith({ action: "move", path: "a.ts", destination: "src/new.ts" });
  await waitFor(() => expect(session.store.getState().active).toBe("src/new.ts"));
  expect(session.find("a.ts")).toBeUndefined();
});

it("preserves the requested folder path on failure for retry", async () => {
  await openExplorer();
  api.fileAction.mockRejectedValueOnce(new Error("Folder exists"));
  const dialog = await request("New folder", "src");
  expect(await dialog.findByRole("alert")).toHaveTextContent("Folder exists");
  expect(dialog.getByLabelText("Path from checkout root")).toHaveValue("src");
  fireEvent.change(dialog.getByLabelText("Path from checkout root"), { target: { value: "lib" } });
  await act(async () => { fireEvent.click(dialog.getByRole("button", { name: "New folder" })); });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(api.fileAction).toHaveBeenLastCalledWith({ action: "create_directory", path: "lib" });
});

it("preserves dirty children when their folder is selected for deletion", async () => {
  const session = await openExplorer();
  await act(async () => { await session.open("src/b.ts"); session.update("src/b.ts", { text: "unsaved" }); });
  choose("src");
  const dialog = await request("Delete");
  expect(await dialog.findByRole("alert")).toHaveTextContent("Save or close the edited files first");
  expect(api.fileAction).not.toHaveBeenCalled();
  expect(session.find("src/b.ts")?.text).toBe("unsaved");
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
