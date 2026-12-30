import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Project, Thread } from "../../../../api/types";
import { DRAFT_KEY, useDraftStore } from "../../../../product/state/draftStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { DraftView } from "../index";

vi.mock("../../../../product/shell/shortcuts", async (original) => ({
  ...(await original<typeof import("../../../../product/shell/shortcuts")>()),
  useCommand: () => undefined,
}));
vi.mock("../../../workspace/app-chrome/GitHubStarPrompt", () => ({ recordUserPrompt: () => undefined }));
vi.mock("../../useDraftModelDefaults", () => ({
  useDraftModelDefaults: () => ({
    installed: [], engine: null, model: null, effort: null,
    loading: false, error: null, explicit: false, overridden: false,
    choose: () => undefined, reload: () => undefined,
  }),
}));
vi.mock("../../../repos", async (original) => ({
  ...(await original<typeof import("../../../repos")>()),
  useRepos: () => ({ view: null }),
}));

const PROJECT: Project = {
  id: "p-app", name: "orbyn-app", path: "/repo", trusted: true,
  is_git: true, created_at: "2026-12-08T00:00:00Z", managed: false, scratch: false,
};
const ENGINE = { id: "codex", name: "Codex", installed: true } as EngineStatus;

const worktreeThread = (id: string, purpose: string, updatedAt: string): Thread => ({
  id, project_id: PROJECT.id, title: purpose, engine: "codex", model: null,
  cwd: `/repo/.worktrees/${purpose}`,
  worktree: { path: `/repo/.worktrees/${purpose}`, branch: purpose, base: "main" },
  skill_profile: null, active_run: null, last_run_state: null,
  created_at: updatedAt, updated_at: updatedAt, scratch: false,
});

const currentItems = (menu: HTMLElement) =>
  within(menu).getAllByRole("menuitem").filter((el) => el.getAttribute("aria-current") === "true");

describe("DraftView checkout menu single current item (UX-600)", () => {
  beforeEach(() => {
    installMockFetch();
    window.location.hash = "#/new";
    useUi.setState({ drafts: { [DRAFT_KEY]: "" } });
    useDraftStore.setState({ files: [], snapShots: [], launch: null, missingAttachments: false, reuseWorktree: null, currentCheckout: false });
  });

  afterEach(() => {
    useDraftStore.setState(useDraftStore.getInitialState(), true);
    vi.restoreAllMocks();
  });

  const renderWithPurposes = async (purposes: readonly string[], initialTrigger = "Current checkout") => {
    const threads = Object.fromEntries(
      purposes.map((purpose, idx) => {
        const id = `t-${idx}`;
        return [id, worktreeThread(id, purpose, `2026-12-20T00:00:0${9 - idx}Z`)];
      }),
    );
    useWorkspace.setState({
      projects: { data: [PROJECT], loading: false, error: null },
      engines: { data: [ENGINE], loading: false, error: null },
      threads,
      managed: { data: null, loading: false, error: null },
    });
    render(<DraftView projectId={PROJECT.id} />);
    const trigger = await screen.findByRole("button", { name: initialTrigger });
    expect(trigger).toBeVisible();
    return trigger;
  };

  it("announces one aria-current item across current checkout, new worktree, matched/long reuse, and Escape focus return", async () => {
    const user = userEvent.setup();
    const longPurpose = "audit-very-long-purpose-very-long-purpose-very-long-purpose-demo";
    await renderWithPurposes(["approval-timeout", "fix-login", longPurpose]);

    // 1. Current checkout
    await user.click(screen.getByRole("button", { name: "Current checkout" }));
    let menu = await screen.findByRole("menu", { name: "checkout" });
    expect(currentItems(menu).map((el) => el.textContent)).toEqual(["Current checkout"]);

    // 2. New worktree
    await user.click(within(menu).getByRole("menuitem", { name: "New worktree" }));
    const newBtn = await screen.findByRole("button", { name: "New worktree" });
    expect(newBtn).toHaveFocus();
    await user.click(newBtn);
    menu = await screen.findByRole("menu", { name: "checkout" });
    expect(currentItems(menu).map((el) => el.textContent)).toEqual(["New worktree"]);

    // 3a. Reused worktree WITH matching recent entry ("approval-timeout")
    await user.click(within(menu).getByRole("menuitem", { name: "approval-timeout" }));
    const reuseBtn = await screen.findByRole("button", { name: "This worktree" });
    expect(reuseBtn).toHaveFocus();
    await user.click(reuseBtn);
    menu = await screen.findByRole("menu", { name: "checkout" });
    expect(currentItems(menu).map((el) => el.textContent)).toEqual(["This worktree: approval-timeout"]);
    expect(within(menu).queryByRole("menuitem", { name: "approval-timeout" })).toBeNull();
    expect(within(menu).getByRole("menuitem", { name: "fix-login" })).not.toHaveAttribute("aria-current");

    // 3b. Reused worktree WITH long purpose name
    await user.click(within(menu).getByRole("menuitem", { name: longPurpose }));
    await user.click(await screen.findByRole("button", { name: "This worktree" }));
    menu = await screen.findByRole("menu", { name: "checkout" });
    expect(currentItems(menu).map((el) => el.textContent)).toEqual([`This worktree: ${longPurpose}`]);

    // 5. Switch to another recent choice, switch back to New worktree and Current checkout, then dismiss with Escape
    await user.click(within(menu).getByRole("menuitem", { name: "fix-login" }));
    const updatedBtn = await screen.findByRole("button", { name: "This worktree" });
    expect(updatedBtn).toHaveFocus();
    await user.click(updatedBtn);
    menu = await screen.findByRole("menu", { name: "checkout" });
    expect(currentItems(menu).map((el) => el.textContent)).toEqual(["This worktree: fix-login"]);

    await user.click(within(menu).getByRole("menuitem", { name: "New worktree" }));
    const backToNewBtn = await screen.findByRole("button", { name: "New worktree" });
    expect(backToNewBtn).toHaveFocus();
    await user.click(backToNewBtn);
    menu = await screen.findByRole("menu", { name: "checkout" });
    expect(currentItems(menu).map((el) => el.textContent)).toEqual(["New worktree"]);
    expect(within(menu).getByRole("menuitem", { name: "This worktree: fix-login" })).not.toHaveAttribute("aria-current");
    expect(within(menu).queryByRole("menuitem", { name: "fix-login" })).toBeNull();

    await user.click(within(menu).getByRole("menuitem", { name: "Current checkout" }));
    const currentBtn = await screen.findByRole("button", { name: "Current checkout" });
    expect(currentBtn).toHaveFocus();
    await user.click(currentBtn);
    menu = await screen.findByRole("menu", { name: "checkout" });
    expect(currentItems(menu).map((el) => el.textContent)).toEqual(["Current checkout"]);
    expect(within(menu).queryByRole("menuitem", { name: /^This worktree/ })).toBeNull();
    expect(within(menu).getByRole("menuitem", { name: "fix-login" })).not.toHaveAttribute("aria-current");

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "checkout" })).toBeNull();
    expect(currentBtn).toHaveFocus();
  });

  it("announces one unambiguous aria-current item for a reused worktree without a matching recent entry", async () => {
    const user = userEvent.setup();
    useDraftStore.setState({ reuseWorktree: "older-worktree" });
    const trigger = await renderWithPurposes(["approval-timeout", "fix-login"], "This worktree");

    await user.click(trigger);
    const menu = await screen.findByRole("menu", { name: "checkout" });
    expect(currentItems(menu).map((el) => el.textContent)).toEqual(["This worktree: older-worktree"]);
    expect(within(menu).getByRole("menuitem", { name: "approval-timeout" })).not.toHaveAttribute("aria-current");
    expect(within(menu).getByRole("menuitem", { name: "fix-login" })).not.toHaveAttribute("aria-current");
    await user.keyboard("{Escape}");
    expect(trigger).toHaveFocus();
  });
});
