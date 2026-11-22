import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../api/client";
import type { FsListing } from "../../api/types";
import { FolderBrowser } from "./FolderBrowser";

const home: FsListing = {
  path: "C:\\Users\\person", parent: "C:\\Users",
  entries: [{ name: "Code", path: "C:\\Users\\person\\Code", is_git: false }],
};
afterEach(() => vi.restoreAllMocks());

it("cannot confirm the previous folder while opening a child or after that child fails", async () => {
  const user = userEvent.setup();
  let rejectChild!: (failure: unknown) => void;
  const child = new Promise<FsListing>((_resolve, reject) => { rejectChild = reject; });
  vi.spyOn(api, "browse").mockImplementation((path) => path === null ? Promise.resolve(home) : child);
  const onChoose = vi.fn();
  render(<FolderBrowser actionLabel="Add this folder" onChoose={onChoose} />);
  const choose = screen.getByRole("button", { name: "Add this folder" });
  await screen.findByRole("button", { name: "Code" });
  expect(choose).toBeEnabled();
  await user.click(screen.getByRole("button", { name: "Code" }));
  await waitFor(() => expect(choose).toBeDisabled());
  await user.click(choose);
  expect(onChoose).not.toHaveBeenCalled();
  await act(async () => { rejectChild(new ApiFailure("io", "The drive is unavailable.", 400)); });
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't read this folder");
  expect(choose).toBeDisabled();
  await user.click(choose);
  expect(onChoose).not.toHaveBeenCalled();
});

it("permits a successfully read empty Windows drive root and preserves its slash", async () => {
  const user = userEvent.setup();
  const root: FsListing = { path: "D:\\", parent: null, entries: [] };
  vi.spyOn(api, "browse").mockResolvedValue(root);
  const onChoose = vi.fn();
  render(<FolderBrowser actionLabel="Add this folder" onChoose={onChoose} />);
  expect(await screen.findByText("No folders here")).toBeVisible();
  expect(screen.getByRole("button", { name: "Up" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Add this folder" }));
  expect(onChoose).toHaveBeenCalledExactlyOnceWith("D:\\");
});


it("starts at the supplied directory and commits typed navigation only on Enter", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "browse").mockImplementation(async (path) => ({ path: path ?? home.path, parent: null, entries: [] }));
  render(<FolderBrowser initialPath={"D:\\work"} actionLabel="Add this folder" onChoose={vi.fn()} />);
  await waitFor(() => expect(api.browse).toHaveBeenCalledWith("D:\\work", expect.any(AbortSignal)));
  const field = screen.getByRole("textbox", { name: "Folder path" });
  await user.clear(field); await user.type(field, "H:\\");
  expect(api.browse).not.toHaveBeenCalledWith("H:\\", expect.any(AbortSignal));
  expect(screen.getByRole("button", { name: "Add this folder" })).toBeDisabled();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(api.browse).toHaveBeenCalledWith("H:\\", expect.any(AbortSignal)));
  await waitFor(() => expect(screen.getByRole("button", { name: "Add this folder" })).toBeEnabled());
});


it("commits a UNC path on blur and never confirms the preceding folder while it fails", async () => {
  const user = userEvent.setup();
  const onChoose = vi.fn();
  vi.spyOn(api, "browse").mockImplementation(async (path) => {
    if (path?.startsWith("//server")) throw new ApiFailure("io", "Share unavailable", 400);
    return home;
  });
  render(<FolderBrowser actionLabel="Add this folder" onChoose={onChoose} />);
  await screen.findByRole("button", { name: "Code" });
  const field = screen.getByRole("textbox", { name: "Folder path" });
  await user.clear(field); await user.type(field, "//server/share/project");
  expect(api.browse).not.toHaveBeenCalledWith("//server/share/project", expect.any(AbortSignal));
  const choose = screen.getByRole("button", { name: "Add this folder" });
  expect(choose).toBeDisabled();
  await user.click(choose);
  expect(onChoose).not.toHaveBeenCalled();
  await user.tab();
  await waitFor(() => expect(api.browse).toHaveBeenCalledWith("//server/share/project", expect.any(AbortSignal)));
  expect(await screen.findByRole("alert")).toHaveTextContent("Share unavailable");
  expect(choose).toBeDisabled();
});

it("ignores an earlier directory read that finishes after the current drive", async () => {
  const user = userEvent.setup();
  let finishSlow!: (listing: FsListing) => void;
  const slow = new Promise<FsListing>((resolve) => { finishSlow = resolve; });
  vi.spyOn(api, "browse").mockImplementation(async (path) => {
    if (path === "D:/slow") return slow;
    if (path === "H:/") return { path: "H:/", parent: null, entries: [] };
    return home;
  });
  const onChoose = vi.fn();
  render(<FolderBrowser actionLabel="Add this folder" onChoose={onChoose} />);
  await screen.findByRole("button", { name: "Code" });
  const field = screen.getByRole("textbox", { name: "Folder path" });
  await user.clear(field); await user.type(field, "D:/slow{Enter}");
  await user.clear(field); await user.type(field, "H:/{Enter}");
  await waitFor(() => expect(screen.getByRole("button", { name: "Add this folder" })).toBeEnabled());
  await act(async () => { finishSlow({ path: "D:/slow", parent: "D:/", entries: [] }); });
  expect(field).toHaveValue("H:/");
  await user.click(screen.getByRole("button", { name: "Add this folder" }));
  expect(onChoose).toHaveBeenCalledExactlyOnceWith("H:/");
});

it("uses the existing footer pattern for the browser fallback and cancel has focus", async () => {
  vi.spyOn(api, "browse").mockResolvedValue(home);
  const onClose = vi.fn();
  render(<FolderBrowser onClose={onClose} actionLabel="Add this folder" onChoose={vi.fn()} />);
  await screen.findByRole("button", { name: "Code" });
  expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(onClose).toHaveBeenCalledTimes(1);
});
