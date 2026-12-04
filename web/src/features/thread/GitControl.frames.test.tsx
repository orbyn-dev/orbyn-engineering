import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { Thread } from "../../api/types";
import { GitActions } from "./GitControl";

afterEach(() => vi.restoreAllMocks());

const thread: Thread = {
  id: "frame-git-thread", project_id: "frame-git-project", title: "Fix login redirect", engine: "claude", model: "chosen",
  cwd: "/checkout", worktree: null, skill_profile: null, active_run: null, last_run_state: null,
  created_at: "", updated_at: "", scratch: false,
};

it("git: the Git button opens the commit and push menu and the dialog asks for a message and writes nothing until confirmed", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "branches").mockResolvedValue([]);
  const action = vi.spyOn(api, "gitAction");
  render(<GitActions thread={thread} />);
  await user.click(screen.getByRole("button", { name: "Git" }));
  const menu = await screen.findByRole("menu", { name: "Git actions" });
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
    "Commit",
    "Commit and push",
    "Commit, push and create pull request",
    "Push",
    "Create pull request",
    "Publish repository",
  ]);
  await user.click(within(menu).getByRole("menuitem", { name: "Commit and push" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Commit and push" }));
  expect(dialog.getByLabelText("Commit message")).toHaveAttribute("placeholder", "Leave empty to auto-generate");
  expect(dialog.getByRole("button", { name: "Cancel" })).toBeEnabled();
  expect(dialog.getByRole("button", { name: "Commit and push" })).toBeEnabled();
  expect(action).not.toHaveBeenCalled();
});
