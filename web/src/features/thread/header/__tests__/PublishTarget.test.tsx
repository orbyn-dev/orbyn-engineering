import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../../mock/repos";
import { api } from "../../../../api/client";
import type { BranchInfo, Project, Thread, WorkspaceStatus } from "../../../../api/types";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { chooseRepo, setReposApi, type RepoRow, type ThreadRepo } from "../../../repos";
import { GitActions } from "../GitControl";
import { ThreadHeaderMenu } from "../ThreadHeaderMenu";

type MenuMode = "full" | "folded";
let activeThreadId = "";
const makeThread = (id: string): Thread => ({ id, project_id: "P", title: "Task", engine: "claude", model: "chosen", cwd: "/work/task", worktree: null, skill_profile: null, active_run: null, last_run_state: null, created_at: "", updated_at: "", scratch: false });
const makeRow = (id: string, hasRemote = false, branch = "main"): RepoRow => ({ id, name: `Repo ${id}`, path: `/repos/${id}`, is_git: true, trusted: true, branch, branches: [branch], has_remote: hasRemote, primary: id === "P", clone: null });
const mkRepos = (order: string): ThreadRepo[] => Array.from(order, (id) => ({ repo_id: id, name: `Repo ${id}`, branch: `task/${id}`, added: 0, deleted: 0, trusted: true }));

function seed(thread: Thread, rootBranch = "main") {
  useWorkspace.setState({
    threads: { [thread.id]: thread as never },
    projects: { data: [{ id: "P", name: "Project P", path: "/repos/P", trusted: true, is_git: true } as Project], loading: false, error: null },
    managed: { data: { configured: true, default_url: "", library: null, targets: [{ project_id: "P", path: "/repos/P", git_root: "/repos/P", revision: null, branch: rootBranch, dirty: false, worktrees: [], instructions: [], same_name_skills: [], problem: null }] } as WorkspaceStatus, loading: false, error: null },
  });
}

async function openPublish(mode: MenuMode, user: ReturnType<typeof userEvent.setup>, pickRepo?: string) {
  if (mode === "full") {
    if (pickRepo) {
      await user.click(await screen.findByRole("button", { name: /^Repository: / }));
      await user.click(await screen.findByRole("menuitemradio", { name: pickRepo }));
    }
    await user.click(await screen.findByRole("button", { name: /^Git/ }));
    return screen.findByRole("menuitem", { name: "Publish repository" });
  }
  await user.click(screen.getByRole("button", { name: "Thread menu" }));
  (await within(await screen.findByRole("menu", { name: "Thread menu" })).findByRole("menuitem", { name: "Git…" })).focus();
  await user.keyboard("{ArrowRight}");
  const sub = await screen.findByRole("menu", { name: "Git…" });
  if (pickRepo) {
    await user.click(within(sub).getByRole("menuitemradio", { name: pickRepo }));
    await waitFor(() => expect(within(sub).getByRole("menuitemradio", { name: pickRepo })).toHaveAttribute("aria-checked", "true"));
  }
  return within(sub).findByRole("menuitem", { name: "Publish repository" });
}

const renderMenu = (mode: MenuMode, thread: Thread) => mode === "full"
  ? render(<GitActions thread={thread} />)
  : render(<ThreadHeaderMenu thread={thread} overflowActions={{ branch: "main", git: true, prs: false, issues: false, repos: false }} />);

beforeEach(() => { installMockFetch(); vi.spyOn(api, "settings").mockResolvedValue({ snooze_presets: [] } as never); });
afterEach(() => { cleanup(); if (activeThreadId) chooseRepo(activeThreadId, null); activeThreadId = ""; setReposApi(null); vi.restoreAllMocks(); });

it.each([{ mode: "full" as const, order: "AB" }, { mode: "folded" as const, order: "AB" }, { mode: "full" as const, order: "A" }, { mode: "folded" as const, order: "A" }])(
  "UX-834 disables Publish repository in $mode menu for [$order] without P", async ({ mode, order }) => {
    const user = userEvent.setup();
    activeThreadId = `no-p-${order}-${mode}`;
    const thread = makeThread(activeThreadId);
    seed(thread);
    setReposApi(createReposMock({ repositories: [makeRow("P", false), makeRow("A", false), makeRow("B", false)], threads: { [activeThreadId]: mkRepos(order) } }));
    vi.spyOn(api, "branches").mockResolvedValue([{ name: "task/A", current: true, remote: false }] as BranchInfo[]);
    const publishSpy = vi.spyOn(api, "publishProject").mockResolvedValue();
    renderMenu(mode, thread);
    const item = await openPublish(mode, user);
    await waitFor(() => expect(item).toHaveAttribute("title", "Publishing applies to the project's primary repository (not in this thread)."));
    expect(item).toBeDisabled();
    await user.click(item);
    expect(screen.queryByRole("dialog", { name: "Publish repository" })).toBeNull();
    expect(publishSpy).not.toHaveBeenCalled();
  });

it.each([{ mode: "full" as const, order: "PA" }, { mode: "folded" as const, order: "PA" }, { mode: "full" as const, order: "ABP" }, { mode: "folded" as const, order: "ABP" }])(
  "UX-834 handles $order in $mode menu with origin isolation, live branch disclosure, and intercepted payload", async ({ mode, order }) => {
    const user = userEvent.setup();
    activeThreadId = `${order}-${mode}`;
    const thread = makeThread(activeThreadId);
    seed(thread, "main");
    let projectPublished = false;
    const mock = createReposMock({ repositories: [makeRow("P", false, "main"), makeRow("A", true), makeRow("B", false)], threads: { [activeThreadId]: mkRepos(order) } });
    mock.list = async () => ({ repositories: [makeRow("P", projectPublished, "main"), makeRow("A", true), makeRow("B", false)], clone_directory: "~/repos", max_per_thread: 8 });
    setReposApi(mock);
    vi.spyOn(api, "branches").mockImplementation(async (_id, _sig, repoId) => {
      const target = repoId ?? order[0];
      if (target === "A") return [{ name: "task/A", current: true, remote: false }, { name: "origin/main", current: false, remote: true }] as BranchInfo[];
      return [{ name: "feat/live", current: true, remote: false }] as BranchInfo[];
    });
    const publishSpy = vi.spyOn(api, "publishProject").mockImplementation(async () => { projectPublished = true; });
    renderMenu(mode, thread);

    const itemA = await openPublish(mode, user, order === "PA" ? "Repo A" : undefined);
    await waitFor(() => expect(itemA).toHaveAttribute("title", "Publishing applies to the project's primary repository."));
    expect(itemA).toBeDisabled();
    if (mode === "full") await user.keyboard("{Escape}");

    const itemP = mode === "full" ? await openPublish(mode, user, "Repo P") : await (async () => {
      const sub = screen.getByRole("menu", { name: "Git…" });
      await user.click(within(sub).getByRole("menuitemradio", { name: "Repo P" }));
      return within(sub).findByRole("menuitem", { name: "Publish repository" });
    })();
    await waitFor(() => expect(itemP).toBeEnabled());
    await user.click(itemP);

    const dialog = within(await screen.findByRole("dialog", { name: "Publish repository" }));
    const source = within(dialog.getByRole("group", { name: "Publish source" }));
    expect(source.getByText("Repo P")).toBeVisible();
    expect(source.getByText("/repos/P")).toBeVisible();
    expect(source.getByText("main")).toBeVisible();
    expect(dialog.getByRole("note")).toHaveTextContent("Publishes the project root checkout on main, not this thread's worktree on feat/live.");
    expect(publishSpy).not.toHaveBeenCalled();

    const repoInput = dialog.getByLabelText("Repository name");
    await user.clear(repoInput);
    await user.type(repoInput, "org-p");
    await user.click(dialog.getByRole("button", { name: "Publish" }));
    await waitFor(() => expect(publishSpy).toHaveBeenCalledExactlyOnceWith("P", { name: "org-p", private: true }));

    const reopened = await openPublish(mode, user);
    await waitFor(() => expect(reopened).toHaveAttribute("title", "This project already has a remote."));
    expect(reopened).toBeDisabled();
  });

it.each(["full", "folded"] as const)("UX-834 handles remotes, deferred, and failed threadRepos in $mode menu", async (mode) => {
  const user = userEvent.setup();
  activeThreadId = `rem-${mode}`;
  const thread = makeThread(activeThreadId);
  seed(thread);

  setReposApi(createReposMock({ repositories: [makeRow("P", true, "main")], threads: {} }));
  const branchSpy = vi.spyOn(api, "branches").mockResolvedValue([{ name: "main", current: true, remote: false }] as BranchInfo[]);
  renderMenu(mode, thread);
  const configuredOrigin = await openPublish(mode, user);
  await waitFor(() => expect(configuredOrigin).toHaveAttribute("title", "This project already has a remote."));
  expect(configuredOrigin).toBeDisabled();

  cleanup();
  setReposApi(createReposMock({ repositories: null, threads: {} }));
  branchSpy.mockResolvedValue([{ name: "main", current: true, remote: false }, { name: "upstream/main", current: false, remote: true }] as BranchInfo[]);
  renderMenu(mode, thread);
  const nonOrigin = await openPublish(mode, user);
  await waitFor(() => expect(nonOrigin).toBeEnabled());

  cleanup();
  const mock = createReposMock({ repositories: [makeRow("P", false), makeRow("A", false)], threads: {} });
  let resolveRepos!: (rows: ThreadRepo[] | null) => void;
  mock.threadRepos = () => new Promise((resolve) => { resolveRepos = resolve; });
  setReposApi(mock);
  branchSpy.mockResolvedValue([{ name: "task/A", current: true, remote: false }] as BranchInfo[]);
  renderMenu(mode, thread);
  const pending = await openPublish(mode, user);
  expect(pending).toBeDisabled();
  resolveRepos(mkRepos("AB"));
  await waitFor(() => expect(pending).toHaveAttribute("title", "Publishing applies to the project's primary repository (not in this thread)."));

  cleanup();
  mock.threadRepos = async () => { throw new Error("network"); };
  setReposApi(mock);
  renderMenu(mode, thread);
  const failed = await openPublish(mode, user);
  await waitFor(() => expect(failed).toHaveAttribute("title", "Couldn't check thread repositories."));
  expect(failed).toBeDisabled();
});
