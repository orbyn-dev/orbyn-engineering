import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createReposMock } from "../../../mock/repos";
import { ApiFailure } from "../../api/client";
import type { Thread } from "../../api/types";
import { setViewportWidth } from "../../test-support";
import { ReposChip } from "./ReposChip";
import { setReposApi } from "./api";
import type { RepoRow, ReposApi, ReposView } from "./contract";

afterEach(() => { setReposApi(null); vi.unstubAllGlobals(); });
const thread = (id: string) => ({ id, project_id: "p1" }) as Thread;

it("draws nothing, and no error, when the thread's repos route answers 404", async () => {
  const fetching = vi.fn(async () => new Response(JSON.stringify({ code: "not_found", message: "No such route." }), { status: 404 }));
  vi.stubGlobal("fetch", fetching);
  const { container } = render(<ReposChip thread={thread("thread-1")} />);
  await waitFor(() => expect(fetching).toHaveBeenCalledTimes(1));
  await act(async () => { await Promise.resolve(); });
  expect(container).toBeEmptyDOMElement();
});

it("draws no chip for a thread in one repository", async () => {
  setReposApi(createReposMock({ threads: { t: [{ repo_id: "a", name: "a", branch: "x", added: 0, deleted: 0, trusted: true }] } }));
  const { container } = render(<ReposChip thread={thread("t")} />);
  await act(async () => { await Promise.resolve(); });
  expect(container).toBeEmptyDOMElement();
});

it("counts the repositories and opens one row per repository with its branch, counts and trust state", async () => {
  setReposApi(createReposMock());
  render(<ReposChip thread={thread("thread-1")} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Repos 2" }));
  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  expect(within(popover).getByText("Working in 2 repositories")).toBeVisible();
  expect(within(popover).getAllByText("fix/login")).toHaveLength(3); // two rows and the task folder line
  expect(within(popover).getByLabelText("4 added")).toBeVisible();
  expect(within(popover).getAllByText("Trusted")).toHaveLength(2);
  expect(within(popover).getByText("Each repository has its own branch for this thread")).toBeVisible();
});

it("adds only a trusted repository of the project, with one write", async () => {
  const mock = createReposMock({ threads: { t: [
    { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
    { repo_id: "orbyn-notes", name: "orbyn-notes", branch: "fix/login", added: 0, deleted: 0, trusted: true },
  ] } });
  setReposApi(mock);
  render(<ReposChip thread={thread("t")} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Repos 2" }));
  await user.click(await screen.findByRole("button", { name: "Add a repository to this thread…" }));
  expect(await screen.findAllByRole("menuitem")).toHaveLength(1);
  await user.click(screen.getByRole("menuitem", { name: "orbyn-planner" }));
  await waitFor(() => expect(mock.writes).toEqual(["thread-add:t:orbyn-planner"]));
  expect(await screen.findByRole("button", { name: "Repos 3" })).toBeVisible();
});

it("opens as a sheet on a phone", async () => {
  setViewportWidth(390);
  setReposApi(createReposMock());
  render(<ReposChip thread={thread("thread-1")} />);
  await userEvent.click(await screen.findByRole("button", { name: "Repos 2" }));
  const sheet = await screen.findByRole("dialog", { name: "Repositories" });
  expect(within(sheet).getByRole("button", { name: "Close" })).toBeVisible();
  expect(within(sheet).getByText("Working in 2 repositories")).toBeVisible();
});

it("shows the task folder as text with its one branch, and copies the path on request", async () => {
  setReposApi(createReposMock());
  render(<ReposChip thread={thread("thread-1")} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Repos 2" }));
  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  const line = await within(popover).findByLabelText("Task folder");
  expect(within(line).getByText("~/Library/Application Support/Orbyn/threads/thread-1")).toBeVisible();
  expect(line.querySelector("a")).toBeNull();
  await user.click(within(line).getByRole("button", { name: "Copy task folder path" }));
  await waitFor(async () => expect(await navigator.clipboard.readText()).toBe("~/Library/Application Support/Orbyn/threads/thread-1"));
});

it("draws no task folder line when the service has no task folder route", async () => {
  const mock = createReposMock();
  mock.taskFolder = async () => null;
  setReposApi(mock);
  render(<ReposChip thread={thread("thread-1")} />);
  await userEvent.click(await screen.findByRole("button", { name: "Repos 2" }));
  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  expect(within(popover).queryByLabelText("Task folder")).toBeNull();
});

it("says how many repositories the task folder holds out of the most a thread can have, and updates after an add", async () => {
  setReposApi(createReposMock({ maxPerThread: 5, threads: { t: [
    { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
    { repo_id: "orbyn-notes", name: "orbyn-notes", branch: "fix/login", added: 0, deleted: 0, trusted: true },
  ] } }));
  render(<ReposChip thread={thread("t")} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Repos 2" }));
  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  expect(await within(popover).findByText("2 of 5 repositories")).toBeVisible();
  await user.click(within(popover).getByRole("button", { name: "Add a repository to this thread…" }));
  await user.click(screen.getByRole("menuitem", { name: "orbyn-planner" }));
  expect(await within(popover).findByText("3 of 5 repositories")).toBeVisible();
});

it("keeps the thread as it was and says why when the service refuses an add", async () => {
  const mock = createReposMock({ threads: { t: [
    { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
    { repo_id: "orbyn-notes", name: "orbyn-notes", branch: "fix/login", added: 0, deleted: 0, trusted: true },
  ] } });
  setReposApi(mock);
  mock.rejectNext("thread-add", new ApiFailure("invalid", "orbyn-planner already has a branch named fix/login.", 400));
  render(<ReposChip thread={thread("t")} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Repos 2" }));
  await user.click(await screen.findByRole("button", { name: "Add a repository to this thread…" }));
  await user.click(screen.getByRole("menuitem", { name: "orbyn-planner" }));
  await waitFor(() => expect(mock.writes).toEqual(["thread-add:t:orbyn-planner"]));
  expect(await screen.findByRole("button", { name: "Repos 2" })).toBeVisible();
});

it("t3gap-repos-thread-popover-narrow: keeps a popover at 640 px with full-text tooltips and a flex task-branch container", async () => {
  setViewportWidth(640);
  const longRoot = "~/Library/Application Support/Orbyn/threads/th_8f21/worktrees/platform-core";
  const longBranch = "fix/login-redirect-preserve-query-params";
  const primaryName = "orbyn-engineering-platform-services-core";
  const secondaryName = "orbyn-planner-calendar-sync";
  const threadRepos = [
    { repo_id: "p1", name: primaryName, branch: longBranch, added: 4, deleted: 3, trusted: true },
    { repo_id: "r2", name: secondaryName, branch: longBranch, added: 3, deleted: 0, trusted: true },
  ];
  const mock = createReposMock({ threads: { t: threadRepos } });
  mock.taskFolder = async () => ({
    root: longRoot,
    branch: longBranch,
    max_per_thread: 8,
    repos: threadRepos,
  });
  setReposApi(mock);
  render(<ReposChip thread={thread("t")} />);
  await userEvent.click(await screen.findByRole("button", { name: "Repos 2" }));

  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  expect(popover).toHaveClass("pulls-pop");
  expect(popover).not.toHaveClass("pulls-sheet");
  expect(within(popover).queryByRole("button", { name: "Close" })).toBeNull();

  const taskLine = await within(popover).findByLabelText("Task folder");
  expect(taskLine.querySelector(".repos-path")).toHaveAttribute("title", longRoot);
  const taskBranchWrap = taskLine.querySelector(".repos-task-branch");
  expect(taskBranchWrap).not.toBeNull();
  expect(taskBranchWrap?.querySelector(".repos-task-branch-label")).toHaveTextContent("One branch for every repository:");
  expect(taskBranchWrap?.textContent).toBe(`One branch for every repository: ${longBranch}`);
  expect(taskBranchWrap?.querySelector(".repos-branch")).toHaveAttribute("title", longBranch);

  const rows = popover.querySelectorAll(".repos-pop-row");
  expect(rows).toHaveLength(2);
  expect(rows[0]?.querySelector(".repos-name")).toHaveAttribute("title", primaryName);
  expect(rows[0]?.querySelector(".repos-branch")).toHaveAttribute("title", longBranch);
  expect(rows[1]?.querySelector(".repos-name")).toHaveAttribute("title", secondaryName);
  expect(rows[1]?.querySelector(".repos-branch")).toHaveAttribute("title", longBranch);
});

it("shows loading status while list() is pending instead of claiming all repositories are in the thread, then enables Add", async () => {
  let resolveList!: (view: ReposView | null) => void;
  const mock = createReposMock({ threads: { t: [
    { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
    { repo_id: "orbyn-notes", name: "orbyn-notes", branch: "fix/login", added: 0, deleted: 0, trusted: true },
  ] } });
  const pendingView = await mock.list("p1");
  mock.list = vi.fn<ReposApi["list"]>(() => new Promise<ReposView | null>((resolve) => { resolveList = resolve; }));
  setReposApi(mock);
  render(<ReposChip thread={thread("t")} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Repos 2" }));

  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  const addButton = within(popover).getByRole("button", { name: "Add a repository to this thread…" });
  expect(addButton).toBeDisabled();
  expect(addButton).toHaveAttribute("aria-busy", "true");
  expect(addButton).toHaveAttribute("title", "Loading project repositories…");
  expect(addButton.getAttribute("title")).not.toMatch(/Every trusted repository/);
  expect(within(popover).getByRole("status")).toHaveTextContent("Loading repositories…");
  expect(within(popover).queryByRole("alert")).toBeNull();

  await act(async () => {
    resolveList(pendingView);
    await Promise.resolve();
  });

  await waitFor(() => expect(addButton).toBeEnabled());
  expect(addButton).not.toHaveAttribute("aria-busy");
  expect(addButton).not.toHaveAttribute("title");
  expect(within(popover).queryByRole("status")).toBeNull();
  await user.click(addButton);
  expect(await screen.findByRole("menuitem", { name: "orbyn-planner" })).toBeVisible();
});

it("shows a visible failure alert and keyboard-accessible Retry on 503, then recovers cleanly", async () => {
  const mock = createReposMock({ threads: { t: [
    { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
    { repo_id: "orbyn-notes", name: "orbyn-notes", branch: "fix/login", added: 0, deleted: 0, trusted: true },
  ] } });
  const recoveredView = await mock.list("p1");
  const listSpy = vi.fn<ReposApi["list"]>()
    .mockRejectedValueOnce(new ApiFailure("service_unavailable", "Service temporarily unavailable.", 503))
    .mockImplementationOnce(async () => recoveredView);
  mock.list = listSpy;
  setReposApi(mock);
  render(<ReposChip thread={thread("t")} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Repos 2" }));

  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  const alert = await within(popover).findByRole("alert");
  expect(alert).toHaveTextContent("Couldn't load project repositories. Service temporarily unavailable.");
  const addButton = within(popover).getByRole("button", { name: "Add a repository to this thread…" });
  expect(addButton).toBeDisabled();
  expect(addButton).toHaveAttribute("title", "Couldn't load project repositories.");
  expect(addButton.getAttribute("title")).not.toMatch(/Every trusted repository/);

  const retryButton = within(alert).getByRole("button", { name: "Retry" });
  expect(retryButton).toBeVisible();
  retryButton.focus();
  expect(retryButton).toHaveFocus();
  await user.keyboard("{Enter}");

  await waitFor(() => expect(listSpy).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(addButton).toBeEnabled());
  expect(within(popover).queryByRole("alert")).toBeNull();
  expect(addButton).not.toHaveAttribute("title");
  expect(addButton).toHaveFocus();
});

it("explains completed-empty when remaining project entries are untrusted, non-Git, cloning, or failed", async () => {
  const row = (id: string, over: Partial<RepoRow> = {}): RepoRow => ({
    id,
    name: id,
    path: `~/Documents/Github/${id}`,
    is_git: true,
    trusted: true,
    branch: "main",
    branches: ["main"],
    has_remote: true,
    primary: false,
    clone: null,
    ...over,
  });
  const mock = createReposMock({
    maxPerThread: 8,
    repositories: [
      row("orbyn-engineering", { primary: true }),
      row("orbyn-planner"),
      row("orbyn-untrusted", { trusted: false }),
      row("orbyn-folder", { is_git: false, branch: null, branches: [] }),
      row("orbyn-cloning", { clone: { state: "cloning", percent: null, message: null } }),
      row("orbyn-failed-clone", { clone: { state: "failed", percent: null, message: "Network error." } }),
    ],
    threads: {
      t: [
        { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
        { repo_id: "orbyn-planner", name: "orbyn-planner", branch: "fix/login", added: 0, deleted: 0, trusted: true },
      ],
    },
  });
  setReposApi(mock);
  render(<ReposChip thread={thread("t")} />);
  await userEvent.click(await screen.findByRole("button", { name: "Repos 2" }));
  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  const addButton = within(popover).getByRole("button", { name: "Add a repository to this thread…" });
  await waitFor(() => expect(addButton).toHaveAttribute("title", "No other trusted, ready Git repositories are available to add."));
  expect(addButton).toBeDisabled();
  expect(within(popover).getByText("No other trusted, ready Git repositories are available to add.")).toBeVisible();
  expect(within(popover).queryByRole("alert")).toBeNull();
});

it("explains when every trusted project repository is already in the thread", async () => {
  const row = (id: string, primary = false): RepoRow => ({
    id,
    name: id,
    path: `~/Documents/Github/${id}`,
    is_git: true,
    trusted: true,
    branch: "main",
    branches: ["main"],
    has_remote: true,
    primary,
    clone: null,
  });
  setReposApi(createReposMock({
    maxPerThread: 8,
    repositories: [row("orbyn-engineering", true), row("orbyn-planner")],
    threads: {
      t: [
        { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
        { repo_id: "orbyn-planner", name: "orbyn-planner", branch: "fix/login", added: 0, deleted: 0, trusted: true },
      ],
    },
  }));
  render(<ReposChip thread={thread("t")} />);
  await userEvent.click(await screen.findByRole("button", { name: "Repos 2" }));
  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  const addButton = within(popover).getByRole("button", { name: "Add a repository to this thread…" });
  await waitFor(() => expect(addButton).toHaveAttribute("title", "Every trusted repository of the project is already in this thread."));
  expect(addButton).toBeDisabled();
  expect(within(popover).getByText("Every trusted repository of the project is already in this thread.")).toBeVisible();
});

it("explains when the thread is already at the repository limit", async () => {
  setReposApi(createReposMock({
    maxPerThread: 2,
    threads: {
      t: [
        { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
        { repo_id: "orbyn-notes", name: "orbyn-notes", branch: "fix/login", added: 0, deleted: 0, trusted: true },
      ],
    },
  }));
  render(<ReposChip thread={thread("t")} />);
  await userEvent.click(await screen.findByRole("button", { name: "Repos 2" }));
  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  const addButton = within(popover).getByRole("button", { name: "Add a repository to this thread…" });
  await waitFor(() => expect(addButton).toHaveAttribute("title", "This thread is already at the limit of 2 repositories."));
  expect(addButton).toBeDisabled();
  expect(addButton.getAttribute("title")).not.toMatch(/Every trusted repository/);
  expect(within(popover).getByText("This thread is already at the limit of 2 repositories.")).toBeVisible();
});

it("enables Add with no disabled-reason title and opens the menu when an eligible repository exists", async () => {
  setReposApi(createReposMock({
    threads: {
      t: [
        { repo_id: "orbyn-engineering", name: "orbyn-engineering", branch: "fix/login", added: 1, deleted: 0, trusted: true },
        { repo_id: "orbyn-notes", name: "orbyn-notes", branch: "fix/login", added: 0, deleted: 0, trusted: true },
      ],
    },
  }));
  render(<ReposChip thread={thread("t")} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Repos 2" }));
  const popover = await screen.findByRole("dialog", { name: "Repositories" });
  const addButton = within(popover).getByRole("button", { name: "Add a repository to this thread…" });
  await waitFor(() => expect(addButton).toBeEnabled());
  expect(addButton).not.toHaveAttribute("title");
  expect(within(popover).queryByRole("alert")).toBeNull();
  expect(within(popover).queryByRole("status")).toBeNull();
  await user.click(addButton);
  expect(await screen.findByRole("menuitem", { name: "orbyn-planner" })).toBeVisible();
});
