import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../mock/repos";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullRequest } from "../../../generated/PullRequest";
import { useWorkspace } from "../../../product/state/workspace";
import { setReposApi } from "../api";
import type { ThreadRepo } from "../contract";
import { RepoGitMenu } from "../RepoGitMenu";

afterEach(() => { setReposApi(null); useWorkspace.setState({ threads: {} }); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

const HEAD_A = "a".repeat(40);
const HEAD_B = "b".repeat(40);
const planner: ThreadRepo = { repo_id: "orbyn-planner", name: "orbyn-planner", branch: "fix/login", added: 3, deleted: 0, trusted: true };
const pull = (number: number, state = "open"): PullRequest => ({
  number: BigInt(number), title: "Fix the feed", url: "https://example.test/pr", state,
  head: "fix/login", base: "main", author: null, draft: false, updated_at: null, labels: [], review_state: null, checks_state: null,
});
const withPull = (state = "open", number = 7, overrides: Partial<ThreadRepo> = {}): ThreadRepo => ({ ...planner, pull_request: pull(number, state), ...overrides });

function setupForge(projectId: string | null = "primary") {
  vi.stubGlobal("fetch", vi.fn(async () => { throw new Error("unexpected fetch"); }));
  useWorkspace.setState({ threads: projectId ? { "thread-1": { id: "thread-1", project_id: projectId } as never } : {} });
  const detail = vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: HEAD_A, pull: pull(7) } as never);
  const merge = vi.spyOn(pullsApi, "threadMerge").mockResolvedValue(undefined);
  const refresh = vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue([]);
  return { detail, merge, refresh };
}

async function openMenu(user: ReturnType<typeof userEvent.setup>, name = "orbyn-planner") {
  await user.click(screen.getByRole("button", { name: `Git actions for ${name}` }));
  return screen.findByRole("menu", { name: `Git menu for ${name}` });
}

async function openMerge(user: ReturnType<typeof userEvent.setup>, name = "orbyn-planner", number = 7, waitReady = true) {
  await openMenu(user, name);
  await user.click(screen.getByRole("menuitem", { name: "Merge…" }));
  const dialog = await screen.findByRole("dialog", { name: `Merge pull request #${number} in ${name}` });
  if (waitReady) await waitFor(() => expect(within(dialog).getByRole("button", { name: "Merge" })).toBeEnabled());
  return dialog;
}

for (const primary of [true, false]) {
  it(`UX-956: discloses full working-tree commit scope and routes primary=${primary}`, async () => {
    setupForge("primary");
    const repo: ThreadRepo = { ...planner, repo_id: primary ? "primary" : planner.repo_id, name: primary ? "primary" : planner.name };
    const mock = createReposMock();
    setReposApi(mock);
    const commit = vi.spyOn(mock, "threadGit").mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<RepoGitMenu threadId="thread-1" repo={repo} onChanged={() => {}} />);
    await openMenu(user, repo.name);
    await user.click(screen.getByRole("menuitem", { name: "Commit…" }));
    const dialog = await screen.findByRole("dialog", { name: `Commit ${repo.name}` });
    expect(dialog.textContent).toMatch(/all (?:files|changes)|entire (?:checkout|working tree)|unstaged|hidden files/i);
    expect(dialog.textContent).toMatch(/unstaged/i);
    expect(dialog.textContent).toMatch(/filters|caps|turn views/i);
    expect(dialog.textContent).toContain(repo.name);
    expect(dialog.textContent).toContain(repo.branch);
    await user.type(within(dialog).getByLabelText("Message"), "Commit all");
    expect(commit).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Commit" }));
    await waitFor(() => expect(commit).toHaveBeenCalledTimes(1));
    expect(commit.mock.calls[0]).toEqual(["thread-1", primary ? null : planner.repo_id, { kind: "commit", message: "Commit all" }]);
  });
}

for (const change of ["stable", "new-head", "different-pull", "closed", "cancel"] as const) {
  it(`UX-957: checks merge identity (${change})`, async () => {
    const { detail, merge } = setupForge("primary");
    setReposApi(createReposMock());
    const user = userEvent.setup();
    const tree = (repo: ThreadRepo) => <RepoGitMenu threadId="thread-1" repo={repo} onChanged={() => {}} />;
    const { rerender } = render(tree(withPull()));
    const dialog = await openMerge(user);
    await user.click(within(dialog).getByRole("checkbox", { name: "Delete the branch" }));
    expect(merge).not.toHaveBeenCalled();
    if (change === "cancel") {
      await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
      expect(merge).not.toHaveBeenCalled();
      return;
    }
    if (change === "different-pull" || change === "closed") {
      rerender(tree(change === "closed" ? withPull("closed") : withPull("open", 8)));
      const current = screen.queryByRole("dialog", { name: /Merge pull request/ });
      if (current) {
        const deletion = within(current).queryByRole("checkbox", { name: "Delete the branch" });
        if (deletion) expect(deletion).not.toBeChecked();
        const confirm = within(current).queryByRole("button", { name: "Merge" });
        if (confirm) expect(confirm).toBeDisabled();
      }
      expect(merge).not.toHaveBeenCalled();
      return;
    }
    if (change === "new-head") {
      detail.mockResolvedValue({ head_sha: HEAD_B, pull: pull(7) } as never);
      merge.mockRejectedValue(new ApiFailure("conflict", "Synthetic head changed", 409));
    }
    await user.click(within(dialog).getByRole("button", { name: "Merge" }));
    await waitFor(() => expect(merge).toHaveBeenCalledTimes(1));
    expect([merge.mock.calls[0]![0], merge.mock.calls[0]![1], merge.mock.calls[0]![3]]).toEqual(["thread-1", 7, planner.repo_id]);
    expect(merge.mock.calls[0]![2].expected_head).toBe(HEAD_A);
    if (change === "new-head") {
      expect(await within(dialog).findByRole("alert")).toHaveTextContent(HEAD_B.slice(0, 8));
      expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
      expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
      merge.mockResolvedValueOnce(undefined);
      await user.click(within(dialog).getByRole("button", { name: `Confirm ${HEAD_B.slice(0, 8)}` }));
      await waitFor(() => expect(within(dialog).getByRole("button", { name: "Merge" })).toBeEnabled());
      await user.click(within(dialog).getByRole("button", { name: "Merge" }));
      await waitFor(() => expect(merge).toHaveBeenCalledTimes(2));
      expect(merge.mock.calls[1]![2]).toMatchObject({ expected_head: HEAD_B, delete_branch: false });
    }
  });
}

it("UX-957: disables Merge while loading, recovers on Retry, and keeps 409 git_failed retryable", async () => {
  const { detail, merge } = setupForge("proj");
  let rejectFirst!: (err: unknown) => void;
  detail.mockImplementationOnce(() => new Promise((_res, rej) => { rejectFirst = rej; }));
  setReposApi(createReposMock());
  const user = userEvent.setup();
  render(<RepoGitMenu threadId="thread-1" repo={withPull()} onChanged={() => {}} />);

  const dialog = await openMerge(user, "orbyn-planner", 7, false);
  expect(within(dialog).getByRole("status")).toHaveTextContent(/Loading pull request details/);
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  rejectFirst(new ApiFailure("unavailable", "Forge read failed.", 503));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Forge read failed.");
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();

  detail.mockResolvedValueOnce({ head_sha: HEAD_A, pull: pull(7) } as never);
  await user.click(within(dialog).getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Merge" })).toBeEnabled());

  merge.mockRejectedValueOnce(new ApiFailure("git_failed", "Base branch protection blocked.", 409));
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Base branch protection blocked.");
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeEnabled();
  merge.mockResolvedValueOnce(undefined);
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(merge).toHaveBeenCalledTimes(2));
});

it("UX-957: enforces capabilities, delete_after_merge, and merge_methods", async () => {
  const { detail, merge } = setupForge("proj");
  setReposApi(createReposMock());
  const user = userEvent.setup();

  detail.mockResolvedValueOnce({ head_sha: HEAD_A, capabilities: ["comment", "review"], pull: pull(7) } as never);
  const first = render(<RepoGitMenu threadId="thread-1" repo={withPull()} onChanged={() => {}} />);
  const denied = await openMerge(user, "orbyn-planner", 7, false);
  expect(await within(denied).findByRole("alert")).toHaveTextContent(/Merging isn.t available/);
  expect(within(denied).getByRole("button", { name: "Merge" })).toBeDisabled();
  await user.click(within(denied).getByRole("button", { name: "Cancel" }));
  first.unmount();

  detail.mockResolvedValueOnce({ head_sha: HEAD_A, capabilities: ["merge"], merge_methods: ["rebase", "merge"], pull: pull(7) } as never);
  render(<RepoGitMenu threadId="thread-1" repo={withPull()} onChanged={() => {}} />);
  const restricted = await openMerge(user);
  expect(within(restricted).getByRole("checkbox", { name: "Delete the branch" })).toBeDisabled();
  await user.click(within(restricted).getByLabelText("Merge method"));
  expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Create a merge commit", "Rebase and merge"]);
  await user.click(screen.getByRole("option", { name: "Rebase and merge" }));
  await user.click(within(restricted).getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(merge).toHaveBeenCalledTimes(1));
  expect(merge.mock.calls[0]![2]).toMatchObject({ method: "rebase", delete_branch: false, expected_head: HEAD_A });
});

it("UX-957: routes detailRepoId and threadMerge repoId accurately for primary and explicit-primary repos", async () => {
  const { detail, merge } = setupForge("proj");
  setReposApi(createReposMock());
  const user = userEvent.setup();

  const r1 = render(<RepoGitMenu threadId="thread-1" repo={withPull("open", 7, { repo_id: "proj", name: "proj" })} onChanged={() => {}} />);
  const d1 = await openMerge(user, "proj", 7);
  await user.click(within(d1).getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(merge).toHaveBeenCalledTimes(1));
  expect(detail).toHaveBeenLastCalledWith("proj", 7, expect.any(AbortSignal), undefined, true, undefined);
  expect(merge.mock.calls[0]![3]).toBeUndefined();
  r1.unmount();

  detail.mockResolvedValueOnce({ head_sha: HEAD_A, pull: pull(9) } as never);
  render(<RepoGitMenu threadId="thread-1" repo={withPull("open", 9, { repo_id: "sec-repo", name: "sec-repo" })} primary={true} onChanged={() => {}} />);
  const d2 = await openMerge(user, "sec-repo", 9);
  await user.click(within(d2).getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(merge).toHaveBeenCalledTimes(2));
  expect(detail).toHaveBeenLastCalledWith("proj", 9, expect.any(AbortSignal), undefined, true, "sec-repo");
  expect(merge.mock.calls[1]![3]).toBeUndefined();
});

it("UX-957: blocks missing project_id, missing head_sha, pull_head_changed refresh, and keeps error after concurrent drift", async () => {
  const { detail, merge } = setupForge(null);
  setReposApi(createReposMock());
  const user = userEvent.setup();

  const noProj = render(<RepoGitMenu threadId="thread-1" repo={withPull()} onChanged={() => {}} />);
  const dNoProj = await openMerge(user, "orbyn-planner", 7, false);
  expect(within(dNoProj).getByRole("alert")).toHaveTextContent("Current commit unavailable.");
  expect(within(dNoProj).getByRole("button", { name: "Merge" })).toBeDisabled();
  expect(detail).not.toHaveBeenCalled();
  noProj.unmount();

  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "proj" } as never } });
  detail.mockResolvedValueOnce({ head_sha: null, pull: pull(7) } as never);
  const noHead = render(<RepoGitMenu threadId="thread-1" repo={withPull()} onChanged={() => {}} />);
  const dNoHead = await openMerge(user, "orbyn-planner", 7, false);
  expect(await within(dNoHead).findByRole("alert")).toHaveTextContent(/Current commit unavailable/);
  expect(within(dNoHead).getByRole("button", { name: "Merge" })).toBeDisabled();
  noHead.unmount();

  detail.mockResolvedValue({ head_sha: HEAD_A, pull: pull(7) } as never);
  merge.mockRejectedValueOnce(new ApiFailure("pull_head_changed", "Head moved.", 409));
  const drifted = render(<RepoGitMenu threadId="thread-1" repo={withPull()} onChanged={() => {}} />);
  const dialog = await openMerge(user);
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent(/Refresh to verify the latest commit/);
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  detail.mockResolvedValueOnce({ head_sha: HEAD_B, pull: pull(7) } as never);
  await user.click(within(dialog).getByRole("button", { name: "Refresh pull request" }));
  expect(await within(dialog).findByRole("button", { name: `Confirm ${HEAD_B.slice(0, 8)}` })).toBeVisible();
  drifted.unmount();

  detail.mockResolvedValue({ head_sha: HEAD_A, pull: pull(7) } as never);
  let rejectInFlight!: (err: unknown) => void;
  merge.mockImplementationOnce(() => new Promise((_res, rej) => { rejectInFlight = rej; }));
  const { rerender } = render(<RepoGitMenu threadId="thread-1" repo={withPull()} onChanged={() => {}} />);
  const dDrift = await openMerge(user);
  await user.click(within(dDrift).getByRole("button", { name: "Merge" }));
  rerender(<RepoGitMenu threadId="thread-1" repo={withPull("open", 8)} onChanged={() => {}} />);
  rejectInFlight(new ApiFailure("pull_head_changed", "Head moved during drift.", 409));
  await waitFor(() => expect(within(dDrift).getByRole("alert")).toHaveTextContent("Head moved during drift."));
  expect(within(dDrift).getByRole("button", { name: "Merge" })).toBeDisabled();
});
