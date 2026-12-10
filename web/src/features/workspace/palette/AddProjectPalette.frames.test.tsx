import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api as client } from "../../../api/client";
import type { FsListing } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { AddProjectPalette } from "./AddProjectPalette";

beforeEach(() => {
  const mock = installMockFetch();
  mock.handle("PUT", "/api/preferences", { values: { add_project_base_directory: "~/Documents/Github" } });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("add-project: filters the typed folder's subfolders with short names, Git repo badges, Choose folder… and current-folder Add", async () => {
  const listings: Record<string, FsListing> = {
    "/Users/me": { path: "/Users/me", parent: "/Users", entries: [] },
    "/Users/me/Documents/Github/": {
      path: "/Users/me/Documents/Github",
      parent: "/Users/me/Documents",
      entries: [
        { name: "orbyn-engine", path: "/Users/me/Documents/Github/orbyn-engine", is_git: true },
        { name: "orbyn-planner", path: "/Users/me/Documents/Github/orbyn-planner", is_git: true },
        { name: "orbyn-references", path: "/Users/me/Documents/Github/orbyn-references", is_git: false },
        { name: "other", path: "/Users/me/Documents/Github/other", is_git: false },
      ],
    },
  };
  vi.spyOn(client, "browse").mockImplementation(async (path) => listings[path ?? "/Users/me"] ?? { path: path ?? "", parent: null, entries: [] });
  const user = userEvent.setup();
  render(<AddProjectPalette onClose={() => {}} onSubdialog={() => {}} />);
  const field = await screen.findByRole("textbox", { name: "Folder path" });
  expect(field).toHaveAttribute("placeholder", "Enter a folder path");
  await waitFor(() => expect(field).toHaveValue("~/"));
  expect(screen.getByRole("button", { name: /Choose folder…/ })).toHaveTextContent(/⌘O|Ctrl O/);
  await user.type(field, "Documents/Github/orb");
  expect(field).toHaveValue("~/Documents/Github/orb");
  expect(await screen.findByText("Folders")).toBeVisible();
  expect(screen.getByRole("button", { name: /Add [“"]Github[”"]/ })).toBeVisible();

  const row = await screen.findByRole("button", { name: /^orbyn-engine/ });
  expect(row).toHaveTextContent("orbyn-engine");
  expect(row).toHaveTextContent("Git repo");
  expect(row).not.toHaveTextContent("~/Documents/Github/orbyn-engine");
  expect(screen.getByRole("button", { name: "Add orbyn-engine" })).toBeVisible();

  expect(screen.getByRole("button", { name: /^orbyn-planner/ })).toHaveTextContent("Git repo");
  expect(screen.getByRole("button", { name: "Add orbyn-planner" })).toBeVisible();

  const plain = screen.getByRole("button", { name: "orbyn-references" });
  expect(plain).toHaveTextContent("orbyn-references");
  expect(plain).not.toHaveTextContent("Folder");
  expect(screen.queryByRole("button", { name: "Add orbyn-references" })).toBeNull();
  expect(screen.queryByRole("button", { name: /other/ })).toBeNull();

  expect(screen.getAllByRole("separator").length).toBeGreaterThan(0);
  expect(screen.getByRole("button", { name: /New project/ })).toHaveTextContent("README and first commit");
  expect(screen.getByRole("button", { name: /Clone a repository/ })).toHaveTextContent("Git URL or owner/name");
});

it("add-project-new: names the folder, says where it is created, and offers Cancel and Create project", async () => {
  const user = userEvent.setup();
  render(<AddProjectPalette onClose={() => {}} onSubdialog={() => {}} />);
  await screen.findByRole("textbox", { name: "Folder path" });
  await user.click(await screen.findByRole("button", { name: /New project/ }));
  const dialog = await screen.findByRole("dialog", { name: "New project" });
  expect(within(dialog).getByRole("heading", { name: "New project" })).toBeVisible();
  const name = within(dialog).getByLabelText("Name");
  await user.type(name, "orbyn-notes");
  expect(name).toHaveValue("orbyn-notes");
  expect(await within(dialog).findByText("~/Documents/Github")).toBeVisible();
  expect(dialog).toHaveTextContent("Created in ~/Documents/Github, your base directory. Change");
  expect(within(dialog).getByRole("link", { name: "Change" })).toBeVisible();
  expect(dialog).toHaveTextContent("Creates a folder with a README and a first commit, so worktrees work.");
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Create project" })).toBeEnabled();
});

it("add-project-clone: takes a Git URL or owner/name, says where it is cloned and offers Cancel and Clone", async () => {
  const user = userEvent.setup();
  render(<AddProjectPalette onClose={() => {}} onSubdialog={() => {}} />);
  await screen.findByRole("textbox", { name: "Folder path" });
  await user.click(await screen.findByRole("button", { name: /Clone a repository/ }));
  const dialog = await screen.findByRole("dialog", { name: "Clone a repository" });
  expect(within(dialog).getByRole("heading", { name: "Clone a repository" })).toBeVisible();
  const field = within(dialog).getByLabelText("Git URL or owner/name");
  await user.type(field, "orbyn-dev/orbyn-notes");
  expect(field).toHaveValue("orbyn-dev/orbyn-notes");
  expect(await within(dialog).findByText("~/Documents/Github")).toBeVisible();
  expect(dialog).toHaveTextContent("Any Git URL works, or an owner/name on GitHub. It is cloned into ~/Documents/Github; progress shows in the sidebar until it finishes.");
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Clone" })).toBeEnabled();
});
