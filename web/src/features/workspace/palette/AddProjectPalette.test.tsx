import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import type { FsListing } from "../../../api/types";
import { AddProjectPalette } from "./AddProjectPalette";

const shell = vi.hoisted(() => ({ attached: true }));
vi.mock("../../../api/shell", async (original) => ({ ...await original<typeof import("../../../api/shell")>(), inDesktopApp: () => shell.attached }));
vi.mock("../api", async (original) => ({ ...await original<typeof import("../api")>(), readPreferences: vi.fn().mockResolvedValue([]) }));

const home: FsListing = { path: "C:\\Users\\person", parent: "C:\\Users", entries: [] };
const work: FsListing = { path: "D:\\work", parent: "D:\\", entries: [{ name: "app", path: "D:\\work\\app", is_git: false }] };
const bridgeWith = (invoke: (command: string, args?: Record<string, unknown>) => unknown) => { (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke }; };
function open() { return render(<AddProjectPalette onClose={vi.fn()} onSubdialog={vi.fn()} />); }
beforeEach(() => {
  shell.attached = true;
  vi.spyOn(api, "browse").mockImplementation(async (path) => path?.startsWith("D:") ? work : home);
  vi.spyOn(api, "addProject").mockImplementation(() => new Promise(() => undefined));
});
afterEach(() => { vi.restoreAllMocks(); delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__; });

it.each(["click", "shortcut"])("%s opens the native picker at the current parent and only Enter adds its result", async (how) => {
  const user = userEvent.setup();
  const invoke = vi.fn().mockResolvedValue("D:\\projects\\app");
  bridgeWith(invoke);
  open();
  const field = screen.getByRole("textbox", { name: "Folder path" });
  await user.clear(field); await user.type(field, "D:\\work\\ap");
  await screen.findByText("D:\\work\\app");
  await user.keyboard("{ArrowDown}{ArrowDown}");
  if (how === "click") await user.click(screen.getByRole("button", { name: /Browse this computer/ }));
  else await user.keyboard("{Control>}o{/Control}");
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("pick_folder", { initialPath: "D:\\work\\" }));
  expect(invoke).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(field).toHaveValue("D:\\projects\\app\\"));
  expect(field).toHaveFocus();
  expect(api.addProject).not.toHaveBeenCalled();
  await user.keyboard("{Enter}");
  expect(api.addProject).toHaveBeenCalledExactlyOnceWith("D:\\projects\\app");
});

it("opens the web fallback at the palette's current directory", async () => {
  shell.attached = false;
  const user = userEvent.setup();
  open();
  const field = screen.getByRole("textbox", { name: "Folder path" });
  await user.clear(field); await user.type(field, "D:\\work\\ap");
  await user.click(screen.getByRole("button", { name: /Browse this computer/ }));
  const dialog = await screen.findByRole("dialog", { name: "Browse this computer" });
  await waitFor(() => expect(dialog.querySelector("input")).toHaveValue("D:\\work"));
});

it("browses a rooted absolute path even if the home read fails", async () => {
  vi.mocked(api.browse).mockImplementation(async (path) => {
    if (path === null) throw new ApiFailure("io", "Home unavailable", 400);
    return work;
  });
  open();
  const user = userEvent.setup();
  const field = screen.getByRole("textbox", { name: "Folder path" });
  await user.clear(field); await user.type(field, "D:\\work\\ap");
  expect(await screen.findByText("D:\\work\\app")).toBeVisible();
});

it("does not add or reopen when a native reply arrives after unmount", async () => {
  const user = userEvent.setup();
  let resolve!: (path: string | null) => void;
  const invoke = vi.fn(() => new Promise((done) => { resolve = done; }));
  bridgeWith(invoke);
  const view = open();
  await user.click(screen.getByRole("button", { name: /Browse this computer/ }));
  expect(invoke).toHaveBeenCalledTimes(1);
  view.unmount();
  await act(async () => { resolve("D:\\late"); });
  expect(api.addProject).not.toHaveBeenCalled();
  expect(screen.queryByRole("textbox", { name: "Folder path" })).toBeNull();
});


it("keeps the draft on native cancel and ignores a second invocation while pending", async () => {
  const user = userEvent.setup();
  let resolve!: (path: string | null) => void;
  const invoke = vi.fn(() => new Promise((done) => { resolve = done; }));
  bridgeWith(invoke);
  open();
  const field = screen.getByRole("textbox", { name: "Folder path" });
  await user.clear(field); await user.type(field, "D:\\work\\ap");
  await user.keyboard("{Control>}o{/Control}");
  await user.keyboard("{Control>}o{/Control}");
  expect(invoke).toHaveBeenCalledTimes(1);
  await act(async () => { resolve(null); });
  expect(field).toHaveValue("D:\\work\\ap");
  expect(field).toHaveFocus();
  expect(api.addProject).not.toHaveBeenCalled();
});

it.each(["reject", "malformed"])("preserves the draft for manual recovery after a %s native response", async (kind) => {
  const user = userEvent.setup();
  bridgeWith(kind === "reject" ? vi.fn().mockRejectedValue("unavailable") : vi.fn().mockResolvedValue({ path: "D:\\wrong" }));
  open();
  const field = screen.getByRole("textbox", { name: "Folder path" });
  await user.clear(field); await user.type(field, "D:\\work\\ap");
  await user.click(screen.getByRole("button", { name: /Browse this computer/ }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Type the path instead.");
  expect(field).toHaveValue("D:\\work\\ap");
  expect(field).toHaveFocus();
  expect(api.addProject).not.toHaveBeenCalled();
  await user.keyboard("{Enter}");
  expect(api.addProject).toHaveBeenCalledExactlyOnceWith("D:\\work\\ap");
});
