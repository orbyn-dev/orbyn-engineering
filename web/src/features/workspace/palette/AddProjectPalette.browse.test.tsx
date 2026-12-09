import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { ApiFailure, api as client } from "../../../api/client";
import { readShellStatus } from "../../../api/shell";
import { installMockFetch } from "../../../test-support";
import { AddProjectPalette } from "./AddProjectPalette";

let mock: MockApi;
/** The folders the service lists: each path holds the subfolders named, and the home folder answers a bare ask. */
const given = (home: string, folders: Record<string, string[]>) => mock.folders.set(home, folders);

beforeEach(() => {
  mock = installMockFetch();
  given("C:\\Users\\me", {});
});
afterEach(() => vi.unstubAllGlobals());

const open = async () => {
  render(<AddProjectPalette onClose={() => {}} onSubdialog={() => {}} />);
  const field = await screen.findByRole("textbox", { name: "Folder path" });
  return { field: field as HTMLInputElement, user: userEvent.setup() };
};

it("starts the field at the home root in the home folder's own style", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"] });
  const { field } = await open();
  await waitFor(() => expect(field).toHaveValue("~\\"));
});

it("keeps a POSIX home on its forward slashes", async () => {
  given("/Users/me", { "/Users/me": ["Documents"] });
  const { field } = await open();
  await screen.findByRole("button", { name: /Documents/ });
  expect(field).toHaveValue("~/");
});

it("writes the folder a person opens in the home's separators, not the other platform's", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"], "C:\\Users\\me\\Documents": [] });
  const { field, user } = await open();
  await user.click(await screen.findByRole("button", { name: /Documents/ }));
  await waitFor(() => expect(field).toHaveValue("~\\Documents\\"));
});

it("labels the row that goes up with the folder's name", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"], "C:\\Users\\me\\Documents": [] });
  const { user } = await open();
  await user.click(await screen.findByRole("button", { name: /Documents/ }));
  const above = await screen.findByRole("button", { name: "Up to me" });
  expect(screen.queryByText("..")).toBeNull();
  // The row still goes up: it opens the folder it is named after.
  await user.click(above);
  expect(await screen.findByRole("button", { name: /Documents/ })).toBeVisible();
});

it("says a folder has none below it, even though the row above is there", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["All Users"], "C:\\Users\\me\\All Users": [] });
  const { user } = await open();
  await user.click(await screen.findByRole("button", { name: /All Users/ }));
  expect(await screen.findByText("No folders here")).toBeVisible();
  expect(screen.getByRole("button", { name: "Up to me" })).toBeVisible();
});

it("says No results when the typed name matches no folder", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"] });
  const { field, user } = await open();
  await screen.findByRole("button", { name: /Documents/ });
  await user.type(field, "zzz");
  expect(await screen.findByText("No results")).toBeVisible();
});

type Win = { __TAURI_INTERNALS__?: { invoke: (command: string) => unknown } };
/** The page inside the desktop app, whose shell answers `pick_folder` with `answer`. */
async function inDesktop(answer: unknown) {
  vi.spyOn(client, "shell").mockResolvedValue({ attached: true, windows: 1, facts: { cli: null, permissions: [] }, background: { paused: false, rule: null, profile: "balanced" } });
  const invoke = vi.fn(() => answer);
  (window as unknown as Win).__TAURI_INTERNALS__ = { invoke };
  await readShellStatus();
  return invoke;
}
afterEach(async () => {
  (window as unknown as Win).__TAURI_INTERNALS__ = undefined;
  vi.spyOn(client, "shell").mockResolvedValue({ attached: false, windows: 0, facts: { cli: null, permissions: [] }, background: { paused: false, rule: null, profile: "balanced" } });
  await readShellStatus();
  vi.restoreAllMocks();
});

it("in the desktop app Browse opens the native dialog and only fills the field with a folder on another drive", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"], "D:\\work": ["app"] });
  const invoke = await inDesktop("D:\\work");
  const added = vi.spyOn(client, "addProject");
  const { field, user } = await open();
  await user.click(await screen.findByRole("button", { name: /Choose folder…/ }));
  await waitFor(() => expect(field).toHaveValue("D:\\work\\"));
  expect(invoke).toHaveBeenCalledWith("pick_folder", { initialPath: "C:\\Users\\me\\" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(await screen.findByRole("button", { name: "app" })).toBeVisible();
  expect(screen.queryByText("D:\\work\\app")).toBeNull();
  expect(screen.getByRole("button", { name: /Add [“"]work[”"]/ })).toBeVisible();
  // Picking never adds: that is the person's Enter on the field or Add button.
  expect(added).not.toHaveBeenCalled();
});

it("opens the native dialog at the typed drive's directory without adding it", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"], "D:\\work": ["app"] });
  const invoke = await inDesktop(null);
  const added = vi.spyOn(client, "addProject");
  const { field, user } = await open();
  await screen.findByRole("button", { name: /Documents/ });
  await user.clear(field);
  await user.type(field, "D:\\work\\ap");
  await screen.findByRole("button", { name: "app" });
  await user.click(screen.getByRole("button", { name: /Choose folder…/ }));
  await waitFor(() => expect(invoke).toHaveBeenCalledExactlyOnceWith("pick_folder", { initialPath: "D:\\work\\" }));
  expect(field).toHaveValue("D:\\work\\ap");
  expect(added).not.toHaveBeenCalled();
});

it("cancelling the native dialog leaves the field and the folder where they were", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"] });
  const invoke = await inDesktop(null);
  const { field, user } = await open();
  await screen.findByRole("button", { name: /Documents/ });
  await user.click(screen.getByRole("button", { name: /Choose folder…/ }));
  await waitFor(() => expect(invoke).toHaveBeenCalled());
  expect(field).toHaveValue("~\\");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("a dialog that fails says so and keeps the field", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"] });
  await inDesktop(42);
  const { field, user } = await open();
  await screen.findByRole("button", { name: /Documents/ });
  await user.click(screen.getByRole("button", { name: /Choose folder…/ }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Type the path instead");
  expect(field).toHaveValue("~\\");
});

it("in a plain browser tab Browse opens the in-app browser at the folder the field names and clears stale browseError on reopen", async () => {
  given("C:\\Users\\me", { "C:\\Users\\me": ["Documents"], "D:\\work": ["app"], "D:\\work\\app": [] });
  vi.spyOn(client, "addProject").mockRejectedValueOnce(new ApiFailure("already_added", "Already added", 409));
  const { field, user } = await open();
  await screen.findByRole("button", { name: /Documents/ });
  await user.clear(field);
  await user.type(field, "D:\\work\\");
  await screen.findByRole("button", { name: "app" });
  await user.click(screen.getByRole("button", { name: /Choose folder…/ }));
  const dialog = await screen.findByRole("dialog", { name: "Browse this computer" });
  expect(await within(dialog).findByText("D:\\work")).toBeVisible();
  const addThis = within(dialog).getByRole("button", { name: "Add this folder" });
  expect(addThis).toBeVisible();
  await user.click(addThis);
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Already added");
  await user.click(within(dialog).getByRole("button", { name: "Close" }));
  await user.click(screen.getByRole("button", { name: /Choose folder…/ }));
  const reopened = await screen.findByRole("dialog", { name: "Browse this computer" });
  expect(within(reopened).queryByRole("alert")).toBeNull();
});

it("adds a Git repo directly via inline Add without drilling in, while clicking the repo name drills in", async () => {
  vi.spyOn(client, "browse").mockImplementation(async (path) => {
    if (!path || path === "/Users/me" || path === "/Users/me/") {
      return {
        path: "/Users/me",
        parent: "/Users",
        entries: [{ name: "orbyn-engine", path: "/Users/me/orbyn-engine", is_git: true }],
      };
    }
    return { path: "/Users/me/orbyn-engine", parent: "/Users/me", entries: [], is_git: true };
  });
  const addSpy = vi.spyOn(client, "addProject").mockResolvedValue({
    id: "p-engine",
    name: "orbyn-engine",
    path: "/Users/me/orbyn-engine",
    trusted: true,
    is_git: true,
    managed: false,
    scratch: false,
    created_at: new Date().toISOString(),
  });
  const onAdded = vi.fn();
  render(<AddProjectPalette onClose={() => {}} onSubdialog={() => {}} onAdded={onAdded} />);
  const field = (await screen.findByRole("textbox", { name: "Folder path" })) as HTMLInputElement;
  const user = userEvent.setup();

  const inlineAdd = await screen.findByRole("button", { name: "Add orbyn-engine" });
  await user.click(inlineAdd);
  await waitFor(() => expect(addSpy).toHaveBeenCalledWith("/Users/me/orbyn-engine"));
  expect(field).toHaveValue("~/");

  await user.click(screen.getByRole("button", { name: /^orbyn-engine/ }));
  await waitFor(() => expect(field).toHaveValue("~/orbyn-engine/"));
  expect(await screen.findByRole("button", { name: /Add [“"]orbyn-engine[”"]/ })).toBeVisible();
});

it("adds the current folder from the strip and shows Git repo badge from FsListing.is_git or parent cache", async () => {
  vi.spyOn(client, "browse").mockImplementation(async (path) => {
    if (!path || path === "/Users/me" || path === "/Users/me/") {
      return {
        path: "/Users/me",
        parent: "/Users",
        entries: [
          { name: "cached-repo", path: "/Users/me/cached-repo", is_git: true },
          { name: "direct-repo", path: "/Users/me/direct-repo", is_git: false },
        ],
      };
    }
    if (path.startsWith("/Users/me/cached-repo")) {
      return { path: "/Users/me/cached-repo", parent: "/Users/me", entries: [] };
    }
    return { path: "/Users/me/direct-repo", parent: "/Users/me", entries: [], is_git: true };
  });
  const addSpy = vi.spyOn(client, "addProject").mockResolvedValue({
    id: "p-cached",
    name: "cached-repo",
    path: "/Users/me/cached-repo",
    trusted: true,
    is_git: true,
    managed: false,
    scratch: false,
    created_at: new Date().toISOString(),
  });
  const { field, user } = await open();

  await user.click(await screen.findByRole("button", { name: /^cached-repo/ }));
  const addStrip = await screen.findByRole("button", { name: /Add [“"]cached-repo[”"]/ });
  const strip = addStrip.closest(".add-project-current") as HTMLElement;
  expect(within(strip).getByText("Git repo")).toBeVisible();
  await user.click(addStrip);
  await waitFor(() => expect(addSpy).toHaveBeenCalledWith("/Users/me/cached-repo"));

  await user.clear(field);
  await user.type(field, "~/direct-repo/");
  const directBtn = await screen.findByRole("button", { name: /Add [“"]direct-repo[”"]/ });
  expect(within(directBtn.closest(".add-project-current") as HTMLElement).getByText("Git repo")).toBeVisible();
});

it("navigates directly on breadcrumb clicks and collapses/expands deep paths", async () => {
  vi.spyOn(client, "browse").mockImplementation(async (path) => {
    const clean = path?.replace(/\/+$/, "") || "/Users/me";
    if (clean === "/Users/me") {
      return { path: "/Users/me", parent: "/Users", entries: [{ name: "a", path: "/Users/me/a", is_git: false }] };
    }
    return { path: clean, parent: clean.split("/").slice(0, -1).join("/") || "/", entries: [] };
  });
  const { field, user } = await open();
  await user.clear(field);
  await user.type(field, "~/a/b/c/d/e/");

  const crumbs = await screen.findByRole("navigation", { name: "Breadcrumb" });
  const expand = within(crumbs).getByRole("button", { name: "Show full path" });
  expect(expand).toBeVisible();
  expect(within(crumbs).queryByRole("button", { name: "a" })).toBeNull();
  await user.click(expand);
  expect(within(crumbs).getByRole("button", { name: "a" })).toBeVisible();
  expect(within(crumbs).getByRole("button", { name: "b" })).toBeVisible();

  await user.click(within(crumbs).getByRole("button", { name: "a" }));
  await waitFor(() => expect(field).toHaveValue("~/a/"));
});

it("shows an alert when add fails and resets busy so a retry succeeds", async () => {
  given("/Users/me", { "/Users/me": ["my-app"], "/Users/me/my-app": [] });
  const project = {
    id: "p-retry",
    name: "my-app",
    path: "/Users/me/my-app",
    trusted: true,
    is_git: false,
    managed: false,
    scratch: false,
    created_at: new Date().toISOString(),
  };
  const addSpy = vi
    .spyOn(client, "addProject")
    .mockRejectedValueOnce(new ApiFailure("add_failed", "Could not add project", 500))
    .mockResolvedValueOnce(project);
  const onAdded = vi.fn();
  render(<AddProjectPalette onClose={() => {}} onSubdialog={() => {}} onAdded={onAdded} />);
  await screen.findByRole("button", { name: /^my-app/ });
  const user = userEvent.setup();

  await user.click(await screen.findByRole("button", { name: /Add [“"]me[”"]/ }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Could not add project");

  const retryBtn = screen.getByRole("button", { name: /Add [“"]me[”"]/ });
  expect(retryBtn).toBeEnabled();
  await user.click(retryBtn);
  await waitFor(() => expect(onAdded).toHaveBeenCalledWith(project));
  expect(addSpy).toHaveBeenCalledTimes(2);
});

it("ignores a duplicate Cmd/Ctrl+Enter press while add is already in flight", async () => {
  given("/Users/me", { "/Users/me": ["my-app"], "/Users/me/my-app": [] });
  let resolveAdd!: (project: Awaited<ReturnType<typeof client.addProject>>) => void;
  const addSpy = vi.spyOn(client, "addProject").mockImplementation(
    () =>
      new Promise((resolve) => {
        resolveAdd = resolve;
      }),
  );
  const onAdded = vi.fn();
  render(<AddProjectPalette onClose={() => {}} onSubdialog={() => {}} onAdded={onAdded} />);
  const field = await screen.findByRole("textbox", { name: "Folder path" });
  await screen.findByRole("button", { name: /^my-app/ });
  const user = userEvent.setup();

  // First ArrowDown highlights "Up to Users" (parent = /Users), second highlights "my-app".
  await user.click(field);
  await user.keyboard("{ArrowDown}{ArrowDown}");
  await user.keyboard("{Control>}{Enter}{/Control}");
  await user.keyboard("{Control>}{Enter}{/Control}");

  expect(addSpy).toHaveBeenCalledTimes(1);
  expect(addSpy).toHaveBeenCalledWith("/Users/me/my-app");

  const project = {
    id: "p-dup",
    name: "my-app",
    path: "/Users/me/my-app",
    trusted: true,
    is_git: false,
    managed: false,
    scratch: false,
    created_at: new Date().toISOString(),
  };
  resolveAdd(project);
  await waitFor(() => expect(onAdded).toHaveBeenCalledWith(project));
});
