import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../mock/repos";
import { api, ApiFailure } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { chooseRepo, setReposApi } from "../../repos";
import { BranchRow, GitActions } from "./GitControl";
import { readyIdentity } from "./fixtures/gitControl";

const thread: Thread = { id: "writing", project_id: "project", title: "Task", engine: "claude", model: "chosen",
  cwd: "/checkout", worktree: null, skill_profile: null, active_run: null, last_run_state: null,
  created_at: "", updated_at: "", scratch: false };

afterEach(() => {
  chooseRepo("writing", null);
  setReposApi(null);
  vi.restoreAllMocks();
});

async function open(label: string) {
  const user = userEvent.setup();
  vi.spyOn(api, "branches").mockResolvedValue([]);
  const action = vi.spyOn(api, "gitAction").mockRejectedValue(new ApiFailure("unsupported", "Generation unavailable. Enter text manually.", 422));
  render(<GitActions thread={thread} />);
  await user.click(screen.getByRole("button", { name: "Git" }));
  await user.click(screen.getByRole("menuitem", { name: label }));
  return { user, action, dialog: within(screen.getByRole("dialog")) };
}

it("opening, typing and cancelling never start generation or Git effects", async () => {
  const { user, action, dialog } = await open("Commit");
  await user.type(dialog.getByLabelText("Commit message"), "draft");
  expect(action).not.toHaveBeenCalled();
  await user.click(dialog.getByRole("button", { name: "Cancel" }));
  expect(action).not.toHaveBeenCalled();
});

it("blank text requests generation only on the explicit action and leaves manual recovery", async () => {
  vi.spyOn(api, "projectForgeIdentity").mockResolvedValue(readyIdentity);
  const { user, action, dialog } = await open("Commit, push and create pull request");
  const submit = dialog.getByRole("button", { name: "Commit, push and create pull request" });
  await waitFor(() => expect(submit).toBeEnabled());
  expect(dialog.getByText(/Leave blank to auto-generate/)).toBeVisible();
  await user.click(submit);
  expect(action).toHaveBeenCalledExactlyOnceWith("writing", { commit_message: "", push: true, pull_request: { title: "", body: "" } });
  expect(await dialog.findByRole("alert")).toHaveTextContent("Generation unavailable");
  await user.type(dialog.getByLabelText("Commit message"), "  keep my text  ");
  await user.type(dialog.getByLabelText("Pull request title"), "Manual title");
  await user.type(dialog.getByLabelText("Description"), "Manual body");
  await user.click(submit);
  expect(action).toHaveBeenLastCalledWith("writing", { commit_message: "  keep my text  ", push: true,
    pull_request: { title: "Manual title", body: "Manual body" } });
});

it("push-only sends no request for generated content", async () => {
  vi.spyOn(api, "projectForgeIdentity").mockResolvedValue(readyIdentity);
  const { user, action, dialog } = await open("Push");
  const submit = dialog.getByRole("button", { name: "Push" });
  await waitFor(() => expect(submit).toBeEnabled());
  expect(dialog.queryByText(/auto-generate/)).toBeNull();
  await user.click(submit);
  expect(action).toHaveBeenCalledExactlyOnceWith("writing", { push: true });
});

it("keeps Push disabled when account verification fails", async () => {
  vi.spyOn(api, "projectForgeIdentity").mockRejectedValue(new ApiFailure("unavailable", "Account unavailable.", 503));
  const { user, action, dialog } = await open("Push");
  expect(await dialog.findByRole("alert")).toHaveTextContent("Account unavailable.");
  const submit = dialog.getByRole("button", { name: "Push" });
  expect(submit).toBeDisabled();
  await user.click(submit);
  expect(action).not.toHaveBeenCalled();
});

it("a generation fallback shows its notice with the result", async () => {
  const { user, action, dialog } = await open("Commit");
  action.mockResolvedValueOnce({ phases: [{ name: "commit", ok: true, message: null, url: null }],
    notice: "Text was not generated, so the thread title was used. This change is too large to generate text." });
  await user.click(dialog.getByRole("button", { name: "Commit" }));
  expect(await dialog.findByRole("status")).toHaveTextContent("thread title was used");
});

it("a name that matches no branch shows the Create row and Enter creates it", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "branches").mockResolvedValue([{ name: "main", current: true, remote: false }] as never);
  const create = vi.spyOn(api, "createBranch").mockResolvedValue(undefined);
  render(<BranchRow thread={thread} branch="main" />);
  await user.click(screen.getByRole("button", { name: "Branch main" }));
  const dialog = within(screen.getByRole("dialog"));
  await user.type(dialog.getByLabelText("Search branches"), "fix/login-2");
  expect(dialog.getByRole("button", { name: /^Create branch “fix\/login-2”/ })).toBeVisible();
  expect(dialog.getByText("Press Enter to create and switch.")).toBeVisible();
  await user.keyboard("{Enter}");
  expect(create).toHaveBeenCalledExactlyOnceWith("writing", "fix/login-2");
});

it("dialog-switch-branch: lists the current branch first with Current, then the others with Remote only, the hint and the close X", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "branches").mockResolvedValue([
    { name: "main", current: false, remote: false },
    { name: "fix/login", current: true, remote: false },
    { name: "feat/settings-icons", current: false, remote: false },
    { name: "release/0.43", current: false, remote: true },
  ] as never);
  render(<BranchRow thread={{ ...thread, id: "frame-switch" }} branch="fix/login" />);
  await user.click(screen.getByRole("button", { name: "Branch fix/login" }));
  const dialog = within(screen.getByRole("dialog", { name: "Switch branch" }));
  expect(dialog.getByRole("heading", { name: "Switch branch" })).toBeVisible();
  expect(dialog.getByRole("textbox", { name: "Search branches" })).toHaveAttribute("placeholder", "Find a branch");
  const rows = await dialog.findAllByRole("listitem");
  expect(rows.map((row) => row.textContent)).toEqual(["fix/loginCurrent", "main", "feat/settings-icons", "release/0.43Remote only"]);
  expect(within(rows[0]!).getByRole("button")).toBeDisabled();
  expect(dialog.getByText("Pick a branch to switch.")).toBeVisible();
  expect(dialog.queryByRole("button", { name: /^Create branch/ })).toBeNull();
  expect(dialog.getByRole("button", { name: "Close" })).toBeVisible();
});

it("dialog-switch-branch-create: a name that matches no branch ends the list in a Create row with Enter and the create hint, and keeps the close X", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "branches").mockResolvedValue([{ name: "fix/login", current: true, remote: false }] as never);
  render(<BranchRow thread={{ ...thread, id: "frame-create" }} branch="fix/login" />);
  await user.click(screen.getByRole("button", { name: "Branch fix/login" }));
  const dialog = within(screen.getByRole("dialog", { name: "Switch branch" }));
  await dialog.findByText("fix/login");
  const field = dialog.getByRole("textbox", { name: "Search branches" });
  await user.type(field, "fix/login-2");
  expect(field).toHaveValue("fix/login-2");
  const row = dialog.getByRole("button", { name: /^Create branch/ });
  expect(row).toHaveTextContent("Create branch “fix/login-2”Enter");
  expect(dialog.getByText("Press Enter to create and switch.")).toBeVisible();
  expect(dialog.getByRole("button", { name: "Close" })).toBeVisible();
});

it("does not read branches until opening Git and rechecks every time", async () => {
  const user = userEvent.setup();
  const list = vi.spyOn(api, "branches").mockResolvedValue([]);
  render(<GitActions thread={thread} />);
  const button = screen.getByRole("button", { name: "Git" });
  expect(list).not.toHaveBeenCalled();
  await user.click(button);
  expect(list).toHaveBeenCalledTimes(1);
  await user.keyboard("{Escape}");
  await user.click(button);
  expect(list).toHaveBeenCalledTimes(2);
});

it("keeps keyboard focus in Git through loading, cancellation, failure and retry", async () => {
  const user = userEvent.setup();
  let finish!: () => void;
  vi.spyOn(api, "branches")
    .mockImplementation(() => new Promise(() => {}))
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockRejectedValueOnce(new Error("offline"))
    .mockImplementationOnce(() => new Promise((resolve) => { finish = () => resolve([]); }));
  render(<GitActions thread={thread} />);
  const trigger = screen.getByRole("button", { name: "Git" });
  trigger.focus();
  await user.keyboard("{Enter}");
  expect(screen.getByRole("menu")).toHaveFocus();
  expect(screen.getByText("Checking branches…")).toBeVisible();
  await user.keyboard("{Escape}");
  expect(trigger).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(await screen.findByText("Git isn't available in this repository.")).toBeVisible();
  expect(screen.getByRole("menu")).toHaveFocus();
  await user.keyboard("{Escape}{Enter}");
  expect(screen.getByRole("menu")).toHaveFocus();
  finish();
  await waitFor(() => expect(screen.getByRole("menuitem", { name: "Commit" })).toHaveFocus());
  await user.keyboard("{ArrowDown}");
  expect(screen.getByRole("menuitem", { name: "Commit" })).not.toHaveFocus();
  await user.keyboard("{Escape}");
  expect(trigger).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(screen.getByRole("menu")).toHaveFocus();
  expect(screen.getByRole("menuitem", { name: "Commit" })).toBeDisabled();
  await user.keyboard("{Escape}");
  expect(trigger).toHaveFocus();
});

it("folds the current branch into the Git button while preserving its accessible name and Switch branch… action", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "branches").mockResolvedValue([{ name: "feat/topbar", current: true, remote: false }] as never);
  render(<GitActions thread={thread} branch="feat/topbar" />);
  const trigger = screen.getByRole("button", { name: "Git: feat/topbar" });
  expect(trigger).toHaveTextContent("feat/topbar");
  expect(trigger).toHaveAttribute("aria-description", "Current branch · feat/topbar");
  expect(trigger).toHaveAttribute("title", "Git · feat/topbar");
  await user.click(trigger);
  await user.click(await screen.findByRole("menuitem", { name: "Switch branch…" }));
  expect(await screen.findByRole("dialog", { name: "Switch branch" })).toBeVisible();
});

it("folds the current branch and updates .git-trigger when switching repositories in a multi-repo thread", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ threads: { writing: thread as never } });
  setReposApi(
    createReposMock({
      threads: {
        writing: [
          { repo_id: "project", name: "app", branch: "feat/primary", added: 0, deleted: 0, trusted: true },
          { repo_id: "planner", name: "orbyn-planner", branch: "feat/planner", added: 0, deleted: 0, trusted: true },
        ],
      },
    }),
  );
  render(<GitActions thread={thread} branch="feat/primary" />);
  const trigger = screen.getByRole("button", { name: "Git: feat/primary" });
  await waitFor(() => expect(trigger).toHaveTextContent("feat/primary"));
  expect(trigger).toHaveAttribute("aria-description", "Current branch · feat/primary");

  await user.click(await screen.findByRole("button", { name: "Repository: app" }));
  await user.click(await screen.findByRole("menuitemradio", { name: "orbyn-planner" }));

  await waitFor(() => expect(trigger).toHaveTextContent("feat/planner"));
  expect(trigger).toHaveAccessibleName("Git: feat/planner");
  expect(trigger).toHaveAttribute("aria-description", "Current branch · feat/planner");
  expect(trigger).toHaveAttribute("title", "Git · feat/planner");
});
