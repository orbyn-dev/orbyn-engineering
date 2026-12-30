import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createReposMock } from "../../../../mock/repos";
import { ApiFailure, api as client } from "../../../api/client";
import type { Project } from "../../../api/types";
import { pullsApi } from "../../../api/pulls";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { setReposApi, type RepoRow } from "../../repos";
import { AddProjectPalette } from "./AddProjectPalette";
import { openNewProjectDialog as openNew } from "./tests/test-support";

// The publish path is built but not offered yet, so these tests run with the row offered.
vi.mock("./newProjectCreation", async (importOriginal) => ({ ...(await importOriginal<typeof import("./newProjectCreation")>()), PUBLISH_OFFERED: true }));

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  setReposApi(null);
});
afterEach(() => {
  setReposApi(null);
  vi.restoreAllMocks();
});

const publishBox = "Publish to GitHub as a private repository";

async function chooseRocket(user: ReturnType<typeof userEvent.setup>, dialog: HTMLElement) {
  const chooseBtn = within(dialog).getByRole("button", { name: "Choose project icon" });
  expect(chooseBtn).toHaveTextContent("Choose");
  await user.click(chooseBtn);
  const picker = await screen.findByRole("dialog", { name: "Choose project icon" });
  await user.click(within(picker).getByRole("button", { name: "Emoji" }));
  await user.click(within(picker).getByRole("button", { name: "Rocket" }));
  await user.click(within(picker).getByRole("button", { name: "Save icon" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose project icon" })).toBeNull());
}

/** The created project, as the mock's own project list now reads it. */
function listed(name: string): Project | undefined {
  return (mock.handle("GET", "/api/projects").body as Project[]).find((project) => project.name === name);
}

it("draws the Icon row as Automatic and writes the chosen icon after the project exists", async () => {
  const write = vi.spyOn(client, "changeProjectIcon");
  const { user, dialog } = await openNew();
  expect(within(dialog).getByText("Automatic")).toBeVisible();
  await chooseRocket(user, dialog);
  expect(within(dialog).getByRole("button", { name: "Change project icon" })).toHaveTextContent("Change");
  expect(within(dialog).queryByText("Automatic")).toBeNull();
  await user.type(within(dialog).getByLabelText("Name"), "icon-choice");
  await user.click(within(dialog).getByRole("button", { name: "Create project" }));
  await waitFor(() => expect(write).toHaveBeenCalled());
  const change = write.mock.calls[0]?.[0];
  expect(change?.icon).toEqual({ kind: "emoji", emoji: "🚀" });
  expect(Object.keys(change?.expected_revisions ?? {})).toHaveLength(1);
  expect(listed("icon-choice")?.project_icon).toEqual({ kind: "emoji", emoji: "🚀" });
});

it("leaves the publish row out when GitHub is not signed in", async () => {
  mock.reset("pulls-signed-out");
  const forges = vi.spyOn(pullsApi, "forges");
  const { dialog } = await openNew();
  // The row is absent while the status is unknown, and stays absent once the signed-out answer has been applied.
  await waitFor(() => expect(forges).toHaveBeenCalled());
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(within(dialog).queryByRole("checkbox", { name: publishBox })).toBeNull();
});

it("offers private publishing only when GitHub is signed in, unchecked, and changes the confirm", async () => {
  const { user, dialog } = await openNew();
  const box = await within(dialog).findByRole("checkbox", { name: publishBox });
  expect(box).not.toBeChecked();
  expect(within(dialog).getByRole("button", { name: "Create project" })).toBeVisible();
  await user.type(within(dialog).getByLabelText("Name"), "publish-me");
  await user.click(box);
  expect(within(dialog).getByRole("button", { name: "Create and publish…" })).toBeVisible();
});

it("opens Publish on the private repository step and requires a chosen GitHub destination before sending", async () => {
  const project: Project = {
    id: "p-new", name: "publish-me", path: "/Users/dev/orbyn/publish-me", trusted: true, is_git: true,
    managed: true, scratch: false, created_at: "2026-01-01T00:00:00.000Z",
  };
  const repo: RepoRow = {
    id: project.id, name: project.name, path: project.path, is_git: true, trusted: true, branch: "main",
    branches: ["main"], has_remote: false, primary: true, clone: null,
  };
  const primaryPublish = vi.spyOn(client, "publishProject").mockResolvedValue();
  const repos = createReposMock({ repositories: [repo] });
  setReposApi(repos);
  vi.spyOn(client, "createProject").mockResolvedValue(project);
  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  await user.type(within(dialog).getByLabelText("Name"), "publish-me");
  await user.click(await within(dialog).findByRole("checkbox", { name: publishBox }));
  await user.click(within(dialog).getByRole("button", { name: "Create and publish…" }));
  const publish = await screen.findByRole("dialog", { name: "Publish repository" });
  expect(within(publish).getByText("Step 2 of 3 · Repository")).toBeVisible();
  expect(within(publish).getByRole("textbox", { name: "Repository" })).toHaveValue("");
  expect(within(publish).getByRole("button", { name: "Publish" })).toBeDisabled();
  await user.type(within(publish).getByRole("textbox", { name: "Repository" }), "ada/publish-me");
  expect(within(publish).getByRole("radio", { name: /Private/ })).toBeChecked();
  expect(repos.writes).toEqual([]);
  expect(onClose).not.toHaveBeenCalled();
  await user.click(within(publish).getByRole("button", { name: "Publish" }));
  await waitFor(() => expect(primaryPublish).toHaveBeenCalledExactlyOnceWith("p-new", { forge: "github", name: "ada/publish-me", private: true }));
  expect(repos.writes).toEqual([]);
});

it("keeps the created project when the icon write fails, and says so in the dialog", async () => {
  const createSpy = vi.spyOn(client, "createProject");
  mock.fail("/api/settings/projects/icon", 1, 500, "icon_failed", "The icon could not be saved.");
  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  await chooseRocket(user, dialog);
  await user.type(within(dialog).getByLabelText("Name"), "icon-fail");
  await user.click(within(dialog).getByRole("button", { name: "Create project" }));
  expect(await within(dialog).findByRole("alert"))
    .toHaveTextContent("The project was created, but its icon could not be saved. The icon could not be saved.");
  expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
  expect(listed("icon-fail")).toBeDefined();
  expect(useWorkspace.getState().projects.data?.some((project) => project.name === "icon-fail")).toBe(true);
  expect(onClose).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole("button", { name: "Done" }));
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(createSpy).toHaveBeenCalledTimes(1);
  expect(useWorkspace.getState().projects.data?.some((project) => project.name === "icon-fail")).toBe(true);
});

it("finishes the create and says to publish later when the new repository cannot be read", async () => {
  const createSpy = vi.spyOn(client, "createProject");
  setReposApi(createReposMock({ repositories: null }));
  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  await user.type(within(dialog).getByLabelText("Name"), "no-repo");
  await user.click(await within(dialog).findByRole("checkbox", { name: publishBox }));
  await user.click(within(dialog).getByRole("button", { name: "Create and publish…" }));
  expect(await within(dialog).findByText(
    "The project was created. Publish it later from Repositories. The project's repository was not listed yet.",
  )).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
  expect(listed("no-repo")).toBeDefined();
  expect(useWorkspace.getState().projects.data?.some((project) => project.name === "no-repo")).toBe(true);
  expect(onClose).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole("button", { name: "Done" }));
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(createSpy).toHaveBeenCalledTimes(1);
});

it("says why the repository read failed when the project was created but cannot be published", async () => {
  const createSpy = vi.spyOn(client, "createProject");
  const repos = createReposMock();
  vi.spyOn(repos, "list").mockRejectedValue(new ApiFailure("repo_unavailable", "The repository list could not be read.", 503));
  setReposApi(repos);
  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  await user.type(within(dialog).getByLabelText("Name"), "unread-repo");
  await user.click(await within(dialog).findByRole("checkbox", { name: publishBox }));
  await user.click(within(dialog).getByRole("button", { name: "Create and publish…" }));
  expect(await within(dialog).findByText(
    "The project was created. Publish it later from Repositories. The repository list could not be read.",
  )).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
  expect(listed("unread-repo")).toBeDefined();
  expect(useWorkspace.getState().projects.data?.some((project) => project.name === "unread-repo")).toBe(true);
  expect(onClose).not.toHaveBeenCalled();
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(createSpy).toHaveBeenCalledTimes(1);
});

it("does not leave the New project dialog through Change while the create is running", async () => {
  mock.handle("PUT", "/api/preferences", { values: { add_project_base_directory: "/Users/dev/projects" } });
  const project: Project = {
    id: "p-held", name: "held-open", path: "/Users/dev/projects/held-open", trusted: true, is_git: true,
    managed: true, scratch: false, created_at: "2026-01-01T00:00:00.000Z",
  };
  let release!: (project: Project) => void;
  const created = new Promise<Project>((resolve) => { release = resolve; });
  vi.spyOn(client, "createProject").mockReturnValue(created);
  // Opened on the New project view, where a cancel from its Change link is the palette's own onClose.
  const onClose = vi.fn();
  const user = userEvent.setup();
  render(<AddProjectPalette initialView="new" onClose={onClose} onSubdialog={() => {}} />);
  const dialog = await screen.findByRole("dialog", { name: "New project" });
  const change = await within(dialog).findByRole("link", { name: "Change" });
  await user.type(within(dialog).getByLabelText("Name"), "held-open");
  await user.click(within(dialog).getByRole("button", { name: "Create project" }));
  await waitFor(() => expect(change).toHaveAttribute("aria-disabled", "true"));
  await user.click(change);
  expect(screen.getByRole("dialog", { name: "New project" })).toBeVisible();
  expect(onClose).not.toHaveBeenCalled();
  await act(async () => { release(project); });
  await waitFor(() => expect(onClose).toHaveBeenCalled());
});
