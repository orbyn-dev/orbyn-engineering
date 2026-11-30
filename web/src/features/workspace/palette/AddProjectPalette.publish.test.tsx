import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createReposMock } from "../../../../mock/repos";
import { api as client } from "../../../api/client";
import type { Project } from "../../../api/types";
import { pullsApi } from "../../../api/pulls";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { setReposApi, type RepoRow } from "../../repos";
import { AddProjectPalette } from "./AddProjectPalette";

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

async function openNew(onClose: () => void = () => undefined) {
  const user = userEvent.setup();
  render(<AddProjectPalette onClose={onClose} onSubdialog={() => {}} />);
  await screen.findByRole("textbox", { name: "Folder path" });
  await user.click(await screen.findByRole("button", { name: /New project/ }));
  const dialog = await screen.findByRole("dialog", { name: "New project" });
  return { user, dialog };
}

async function chooseRocket(user: ReturnType<typeof userEvent.setup>, dialog: HTMLElement) {
  await user.click(within(dialog).getByRole("button", { name: "Choose a project icon" }));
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
  await new Promise((resolve) => setTimeout(resolve, 0));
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

it("opens Publish on the repository step, private and named, and writes nothing before Publish is pressed", async () => {
  const project: Project = {
    id: "p-new", name: "publish-me", path: "/Users/dev/orbyn/publish-me", trusted: true, is_git: true,
    managed: true, scratch: false, created_at: "2026-01-01T00:00:00.000Z",
  };
  const repo: RepoRow = {
    id: project.id, name: project.name, path: project.path, is_git: true, trusted: true, branch: "main",
    branches: ["main"], has_remote: false, primary: true, clone: null,
  };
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
  expect(within(publish).getByRole("textbox", { name: "Repository" })).toHaveValue("orbyn-dev/publish-me");
  expect(within(publish).getByRole("radio", { name: /Private/ })).toBeChecked();
  expect(repos.writes).toEqual([]);
  expect(onClose).not.toHaveBeenCalled();
  await user.click(within(publish).getByRole("button", { name: "Publish" }));
  await waitFor(() => expect(repos.writes).toEqual(["publish:p-new:orbyn-dev/publish-me:private"]));
});

it("keeps the created project when the icon write fails, and says so in the dialog", async () => {
  mock.fail("/api/settings/projects/icon", 1, 500, "icon_failed", "The icon could not be saved.");
  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  await chooseRocket(user, dialog);
  await user.type(within(dialog).getByLabelText("Name"), "icon-fail");
  await user.click(within(dialog).getByRole("button", { name: "Create project" }));
  expect(await within(dialog).findByRole("alert"))
    .toHaveTextContent("The project was created, but its icon could not be saved. The icon could not be saved.");
  expect(listed("icon-fail")).toBeDefined();
  expect(useWorkspace.getState().projects.data?.some((project) => project.name === "icon-fail")).toBe(true);
  expect(onClose).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole("button", { name: "Done" }));
  expect(onClose).toHaveBeenCalled();
  expect(useWorkspace.getState().projects.data?.some((project) => project.name === "icon-fail")).toBe(true);
});

it("finishes the create and says to publish later when the new repository cannot be read", async () => {
  setReposApi(createReposMock({ repositories: null }));
  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  await user.type(within(dialog).getByLabelText("Name"), "no-repo");
  await user.click(await within(dialog).findByRole("checkbox", { name: publishBox }));
  await user.click(within(dialog).getByRole("button", { name: "Create and publish…" }));
  expect(await within(dialog).findByText("The project was created. Publish it later from Repositories.")).toBeVisible();
  expect(listed("no-repo")).toBeDefined();
  expect(useWorkspace.getState().projects.data?.some((project) => project.name === "no-repo")).toBe(true);
  expect(onClose).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole("button", { name: "Done" }));
  expect(onClose).toHaveBeenCalled();
});
