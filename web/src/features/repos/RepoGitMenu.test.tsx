import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { useWorkspace } from "../../product/state/workspace";
import { useUi } from "../../product/state/ui";
import { createReposMock } from "../../../mock/repos";
import type { ThreadRepo } from "./contract";
import { RepoGitMenu } from "./RepoGitMenu";
import { pullsApi } from "../../api/pulls";
import type { PullRequest } from "../../generated/PullRequest";
import { setReposApi } from "./api";

afterEach(() => { setReposApi(null); useWorkspace.setState({ threads: {} }); vi.restoreAllMocks(); });

const planner: ThreadRepo = { repo_id: "orbyn-planner", name: "orbyn-planner", branch: "fix/login", added: 3, deleted: 0, trusted: true };
const draw = (repo: ThreadRepo = planner, onChanged = () => {}) => {
  const mock = createReposMock();
  setReposApi(mock);
  render(<RepoGitMenu threadId="thread-1" repo={repo} onChanged={onChanged} />);
  return { mock, user: userEvent.setup() };
};
const openMenu = async (user: ReturnType<typeof userEvent.setup>, name = "orbyn-planner") => {
  await user.click(screen.getByRole("button", { name: `Git actions for ${name}` }));
  return screen.findByRole("menu", { name: `Git menu for ${name}` });
};

it("names the repository and its branch at the top and offers that repository's own actions, with no all-repositories action", async () => {
  const { user } = draw();
  const menu = await openMenu(user);
  expect(within(menu).getByText("orbyn-planner · fix/login")).toBeVisible();
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Commit…", "Push", "Create pull request…"]);
  expect(screen.queryByText(/all repositories/i)).toBeNull();
});

it("writes nothing on open, and a Push is one write for one click", async () => {
  let changed = 0;
  const { mock, user } = draw(planner, () => { changed += 1; });
  await openMenu(user);
  expect(mock.writes).toEqual([]);
  await user.dblClick(screen.getByRole("menuitem", { name: "Push" }));
  await waitFor(() => expect(mock.writes).toEqual(["thread-git:thread-1:orbyn-planner:push"]));
  await waitFor(() => expect(changed).toBe(1));
});

it("commits only with a message, once, in this repository", async () => {
  const { mock, user } = draw();
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Commit…" }));
  const dialog = await screen.findByRole("dialog", { name: "Commit orbyn-planner" });
  expect(within(dialog).getByRole("button", { name: "Commit" })).toBeDisabled();
  await user.type(within(dialog).getByRole("textbox", { name: "Message" }), "Fix the feed");
  await user.dblClick(within(dialog).getByRole("button", { name: "Commit" }));
  await waitFor(() => expect(mock.writes).toEqual(["thread-git:thread-1:orbyn-planner:commit"]));
});

it("offers no way to remove the repository from the thread, and no pull", async () => {
  const { user } = draw();
  const menu = await openMenu(user);
  expect(within(menu).queryByRole("menuitem", { name: /remove/i })).toBeNull();
  expect(within(menu).queryByRole("menuitem", { name: "Pull" })).toBeNull();
});

it("leaves repo_id out for the project's primary repository", async () => {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "orbyn-engineering" } as never } });
  const { mock, user } = draw({ ...planner, repo_id: "orbyn-engineering", name: "orbyn-engineering" });
  await openMenu(user, "orbyn-engineering");
  await user.click(screen.getByRole("menuitem", { name: "Push" }));
  await waitFor(() => expect(mock.writes).toEqual(["thread-git:thread-1:primary:push"]));
});

it("offers the shared trust prompt when the service answers repo_untrusted, and trusting it writes the trust route only", async () => {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "proj" } as never } });
  const { mock, user } = draw();
  const base = mock.list.bind(mock);
  mock.list = async (id, signal) => { const view = await base(id, signal); return view && { ...view, repositories: view.repositories.map((row) => (row.id === "orbyn-planner" ? { ...row, trusted: false } : row)) }; };
  mock.threadGit = async () => { throw new ApiFailure("repo_untrusted", "orbyn-planner is not trusted.", 409); };
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Push" }));
  const prompt = await screen.findByRole("dialog", { name: /orbyn-planner/ });
  expect(within(prompt).getByText(/Trusting this folder does not trust/)).toBeVisible();
  await user.click(within(prompt).getByRole("button", { name: /^Trust/ }));
  await waitFor(() => expect(mock.writes).toEqual(["trust:orbyn-planner"]));
});

it("says plainly that a repository that is not the thread's was not found", async () => {
  const { mock, user } = draw();
  mock.threadGit = async () => { throw new ApiFailure("not_found", "gone", 404); };
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Push" }));
  await waitFor(() => expect(useUi.getState().toasts.some((toast) => /isn.t one of this thread.s repositories/.test(toast.text))).toBe(true));
});

it("runs nothing on a repository that is not trusted: every Git action is off and nothing is written", async () => {
  const { mock, user } = draw({ ...planner, trusted: false });
  await openMenu(user);
  for (const name of ["Commit…", "Push", "Create pull request…"]) expect(screen.getByRole("menuitem", { name })).toBeDisabled();
  await user.click(screen.getByRole("menuitem", { name: "Push" }));
  expect(mock.writes).toEqual([]);
});

it("shows hostile names as text", async () => {
  const { user } = draw({ ...planner, name: "<img src=x onerror=alert(1)>", branch: "<b>x</b>" });
  await user.click(screen.getByRole("button", { name: "Git actions for <img src=x onerror=alert(1)>" }));
  expect(await screen.findByText("<img src=x onerror=alert(1)> · <b>x</b>")).toBeVisible();
  expect(document.querySelector("img")).toBeNull();
});

// ---- notices: a push, commit or pull request shows none (the frames draw none) ----
const toastTexts = () => useUi.getState().toasts.map((toast) => toast.text);

it("offers no merge or review item for a repository with no pull request", async () => {
  const { user } = draw();
  const menu = await openMenu(user);
  expect(within(menu).queryByRole("menuitem", { name: /merge|review/i })).toBeNull();
});

it("shows no notice for a push, commit or pull request: the frames draw none", async () => {
  useUi.setState({ toasts: [] });
  const { mock, user } = draw();
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Push" }));
  await waitFor(() => expect(mock.writes).toEqual(["thread-git:thread-1:orbyn-planner:push"]));
  expect(toastTexts()).toEqual([]);
});

// ---- the repository's own pull request: its state, and review and merge routed with this repository's repo_id ----
const pull = (number: number, state = "open"): PullRequest => ({ number: BigInt(number), title: "Fix the feed", url: "https://example.test/pr", state, head: "fix/login", base: "main", author: null, draft: false, updated_at: null, labels: [], review_state: null, checks_state: null });
const withPull = (state = "open", number = 7): ThreadRepo => ({ ...planner, pull_request: pull(number, state) });
const itemNames = (menu: HTMLElement) => within(menu).getAllByRole("menuitem").map((item) => item.textContent);

it("shows the repository's open pull request and offers review and merge instead of creating another", async () => {
  const { user } = draw(withPull());
  const menu = await openMenu(user);
  expect(itemNames(menu)).toEqual(["Commit…", "Push", "Pull request #7Open", "Review…", "Merge…"]);
  const pullItem = within(menu).getByRole("menuitem", { name: "Pull request #7" });
  expect(pullItem).toBeDisabled();
  expect(pullItem).toHaveAccessibleDescription("Open");
  expect(within(menu).getByRole("menuitem", { name: "Commit…" })).toHaveAccessibleDescription("");
});

it.each([["merged", "Merged"], ["closed", "Closed"]])("offers a new pull request again once the repository's last one is %s, and says its state", async (state, word) => {
  const { user } = draw(withPull(state, 143));
  const menu = await openMenu(user);
  expect(itemNames(menu)).toEqual(["Commit…", "Push", `Pull request #143${word}`, "Create pull request…"]);
  const pullItem = within(menu).getByRole("menuitem", { name: "Pull request #143" });
  expect(pullItem).toBeDisabled();
  expect(pullItem).toHaveAccessibleDescription(word);
});

it("reviews with this repository's repo_id, once, and needs a note for requested changes", async () => {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "orbyn-engineering" } as never } });
  vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: "abc", pull: pull(7) } as never);
  const review = vi.spyOn(pullsApi, "threadReview").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue([]);
  let changed = 0;
  const { user } = draw(withPull(), () => { changed += 1; });
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Review…" }));
  const dialog = await screen.findByRole("dialog", { name: "Review pull request #7 in orbyn-planner" });
  await user.click(within(dialog).getByLabelText("Review"));
  await user.click(screen.getByRole("option", { name: "Request changes" }));
  expect(within(dialog).getByRole("button", { name: "Submit review" })).toBeDisabled();
  await user.type(within(dialog).getByRole("textbox", { name: "Note" }), "Handle the empty feed");
  await user.dblClick(within(dialog).getByRole("button", { name: "Submit review" }));
  await waitFor(() => expect(review).toHaveBeenCalledTimes(1));
  expect(review).toHaveBeenCalledWith("thread-1", 7, "request_changes", "Handle the empty feed", "orbyn-planner", "abc");
  await waitFor(() => expect(changed).toBe(1));
});

it("merges with this repository's repo_id, with the method and branch choice, and leaves the credits to the account setting", async () => {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "orbyn-engineering" } as never } });
  const detail = vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: "abc", pull: pull(7) } as never);
  const merge = vi.spyOn(pullsApi, "threadMerge").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue([]);
  const { user } = draw(withPull());
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Merge…" }));
  const dialog = await screen.findByRole("dialog", { name: "Merge pull request #7 in orbyn-planner" });
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Merge" })).toBeEnabled());
  await user.click(within(dialog).getByLabelText("Merge method"));
  await user.click(screen.getByRole("option", { name: "Rebase and merge" }));
  await user.click(within(dialog).getByRole("checkbox", { name: "Delete the branch" }));
  await user.dblClick(within(dialog).getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(merge).toHaveBeenCalledTimes(1));
  expect(detail).toHaveBeenCalledWith("orbyn-engineering", 7, expect.any(AbortSignal), undefined, true, "orbyn-planner");
  expect(merge).toHaveBeenCalledWith("thread-1", 7, { method: "rebase", auto: false, delete_branch: true, strip_credits: false, expected_head: "abc" }, "orbyn-planner");
});

it("leaves repo_id out of the review and merge of the primary repository", async () => {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "orbyn-engineering" } as never } });
  vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: "abc", pull: pull(7) } as never);
  const review = vi.spyOn(pullsApi, "threadReview").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue([]);
  const { user } = draw({ ...withPull(), repo_id: "orbyn-engineering", name: "orbyn-engineering" });
  await openMenu(user, "orbyn-engineering");
  await user.click(screen.getByRole("menuitem", { name: "Review…" }));
  await user.click(await screen.findByRole("button", { name: "Submit review" }));
  await waitFor(() => expect(review).toHaveBeenCalledWith("thread-1", 7, "approve", "", undefined, "abc"));
});

it("shows the service's refusal of a merge and keeps the dialog open", async () => {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "orbyn-engineering" } as never } });
  vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: "abc", pull: pull(7) } as never);
  vi.spyOn(pullsApi, "threadMerge").mockRejectedValue(new ApiFailure("not_mergeable", "Checks are still running.", 409));
  const { user } = draw(withPull());
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Merge…" }));
  const mergeButton = await screen.findByRole("button", { name: "Merge" });
  await waitFor(() => expect(mergeButton).toBeEnabled());
  await user.click(mergeButton);
  expect(await screen.findByRole("alert")).toHaveTextContent("Checks are still running.");
});

it("turns review and merge off on a repository that is not trusted", async () => {
  const { user } = draw({ ...withPull(), trusted: false });
  await openMenu(user);
  expect(screen.getByRole("menuitem", { name: "Review…" })).toBeDisabled();
  expect(screen.getByRole("menuitem", { name: "Merge…" })).toBeDisabled();
});

async function openGitLabReview(capabilities: string[]) {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "orbyn-engineering" } as never } });
  vi.spyOn(pullsApi, "detail").mockResolvedValue({
    forge: "gitlab", capabilities, head_sha: "abc12345",
    pull: { ...pull(7), url: "https://gitlab.example.org/team/planner/-/merge_requests/7" },
  } as never);
  const review = vi.spyOn(pullsApi, "threadReview").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue([]);
  const changed = vi.fn();
  const { user } = draw(withPull(), changed);
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Review…" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Review pull request #7 in orbyn-planner" }));
  const submit = dialog.getByRole("button", { name: "Submit review" });
  return { user, dialog, submit, review, changed };
}

it("submits one GitLab approval for the displayed repository head without offering Request changes", async () => {
  const { user, dialog, submit, review, changed } = await openGitLabReview(["review"]);
  await waitFor(() => expect(submit).toBeEnabled());
  expect(dialog.queryByRole("option", { name: "Request changes" })).toBeNull();
  await user.click(submit);
  await waitFor(() => expect(changed).toHaveBeenCalledTimes(1));
  expect(review).toHaveBeenCalledTimes(1);
  expect(review).toHaveBeenCalledWith("thread-1", 7, "approve", "", "orbyn-planner", "abc12345");
});

it("withholds repository review choices when GitLab only allows comments", async () => {
  const { user, dialog, submit, review } = await openGitLabReview(["comment"]);
  expect(await dialog.findByText(/Reviews aren.t available for this pull request/)).toBeVisible();
  expect(dialog.queryByLabelText("Review")).toBeNull();
  expect(submit).toBeDisabled();
  await user.click(submit);
  expect(review).not.toHaveBeenCalled();
});

it("keeps the note but prevents replay after a partially delivered GitLab repository review", async () => {
  const { user, dialog, submit, review, changed } = await openGitLabReview(["review"]);
  review.mockRejectedValueOnce(new ApiFailure("review_incomplete", "Check the discussion.", 409));
  await waitFor(() => expect(submit).toBeEnabled());
  await user.type(dialog.getByRole("textbox", { name: "Note" }), "Checked the feed.");
  await user.click(submit);
  expect(await dialog.findByText(/This review may already be on the host/)).toBeVisible();
  expect(dialog.getByRole("textbox", { name: "Note" })).toHaveValue("Checked the feed.");
  expect(submit).toBeDisabled();
  await user.click(submit);
  expect(review).toHaveBeenCalledTimes(1);
  expect(review).toHaveBeenCalledWith("thread-1", 7, "approve", "Checked the feed.", "orbyn-planner", "abc12345");
  expect(changed).not.toHaveBeenCalled();
});

async function openMergeFor(repo: ThreadRepo = withPull()) {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "orbyn-engineering" } as never } });
  const headSha = repo.pull_request && "head_sha" in repo.pull_request && typeof (repo.pull_request as { head_sha?: unknown }).head_sha === "string"
    ? (repo.pull_request as { head_sha: string }).head_sha
    : "abc";
  vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: headSha, pull: repo.pull_request ?? pull(7) } as never);
  const merge = vi.spyOn(pullsApi, "threadMerge").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue([]);
  setReposApi(createReposMock());
  const user = userEvent.setup();
  const ui = render(<RepoGitMenu threadId="thread-1" repo={repo} onChanged={() => {}} />);
  await openMenu(user, repo.name);
  await user.click(screen.getByRole("menuitem", { name: "Merge…" }));
  const dialog = await screen.findByRole("dialog", { name: `Merge pull request #${Number(repo.pull_request!.number)} in ${repo.name}` });
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Merge" })).toBeEnabled());
  await user.click(within(dialog).getByLabelText("Merge method"));
  await user.click(screen.getByRole("option", { name: "Rebase and merge" }));
  await user.click(within(dialog).getByRole("checkbox", { name: "Delete the branch" }));
  expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).toBeChecked();
  return { ...ui, user, dialog, merge };
}

it("invalidates pending merge confirmation and resets delete-branch when PR #7 is replaced by PR #8", async () => {
  const { rerender, user, dialog, merge } = await openMergeFor();
  rerender(<RepoGitMenu threadId="thread-1" repo={withPull("open", 8)} onChanged={() => {}} />);
  expect(within(dialog).getByRole("alert")).toHaveTextContent(/Pull request #7 changed to #8/);
  expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).toBeDisabled();
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  expect(merge).not.toHaveBeenCalled();

  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog", { name: /Merge pull request/ })).toBeNull();
  await waitFor(() => expect(screen.getByRole("button", { name: "Git actions for orbyn-planner" })).toHaveFocus());
  vi.mocked(pullsApi.detail).mockResolvedValue({ head_sha: "def", pull: pull(8) } as never);
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Merge…" }));
  const freshDialog = await screen.findByRole("dialog", { name: "Merge pull request #8 in orbyn-planner" });
  await waitFor(() => expect(within(freshDialog).getByRole("button", { name: "Merge" })).toBeEnabled());
  expect(within(freshDialog).getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
  await user.click(within(freshDialog).getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(merge).toHaveBeenCalledTimes(1));
  expect(merge).toHaveBeenCalledWith("thread-1", 8, { method: "squash", auto: false, delete_branch: false, strip_credits: false, expected_head: "def" }, "orbyn-planner");
});

it.each(["closed", "merged"] as const)("invalidates pending merge confirmation when PR #7 becomes %s", async (state) => {
  const { rerender, user, dialog, merge } = await openMergeFor();
  rerender(<RepoGitMenu threadId="thread-1" repo={withPull(state, 7)} onChanged={() => {}} />);
  expect(within(dialog).getByRole("alert")).toHaveTextContent(new RegExp(`Pull request #7 is ${state}`));
  expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  expect(merge).not.toHaveBeenCalled();
});

it("stays invalidated if PR #7 disappears and another pull request later appears", async () => {
  const { rerender, user, dialog, merge } = await openMergeFor();
  rerender(<RepoGitMenu threadId="thread-1" repo={planner} onChanged={() => {}} />);
  expect(within(dialog).getByRole("alert")).toHaveTextContent(/Pull request #7 is no longer available/);
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  rerender(<RepoGitMenu threadId="thread-1" repo={withPull("open", 8)} onChanged={() => {}} />);
  expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  expect(merge).not.toHaveBeenCalled();
});

it("invalidates pending merge confirmation when PR #7 head SHA drifts", async () => {
  const withSha = (headSha: string): ThreadRepo => ({ ...planner, pull_request: Object.assign(pull(7), { head_sha: headSha }) });
  const { rerender, user, dialog, merge } = await openMergeFor(withSha("a".repeat(40)));
  rerender(<RepoGitMenu threadId="thread-1" repo={withSha("b".repeat(40))} onChanged={() => {}} />);
  expect(within(dialog).getByRole("alert")).toHaveTextContent(/Pull request #7 changed/);
  expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  rerender(<RepoGitMenu threadId="thread-1" repo={withSha("a".repeat(40))} onChanged={() => {}} />);
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  expect(merge).not.toHaveBeenCalled();
});

it.each([
  { head: "fix/login-v2" },
  { url: "https://example.test/other" },
  { draft: true },
  { title: "Retitled PR" },
])("invalidates pending merge confirmation on PR #7 metadata drift %o", async (patch) => {
  const { rerender, user, dialog, merge } = await openMergeFor();
  rerender(<RepoGitMenu threadId="thread-1" repo={{ ...planner, pull_request: { ...pull(7), ...patch } }} onChanged={() => {}} />);
  expect(within(dialog).getByRole("alert")).toHaveTextContent(/Pull request #7 changed/);
  expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  expect(merge).not.toHaveBeenCalled();
});

it("keeps server error visible when an in-flight merge rejects after concurrent PR drift", async () => {
  const { rerender, user, dialog, merge } = await openMergeFor();
  let rejectMerge!: (err: unknown) => void;
  merge.mockImplementationOnce(() => new Promise((_res, rej) => { rejectMerge = rej; }));
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  rerender(<RepoGitMenu threadId="thread-1" repo={withPull("open", 8)} onChanged={() => {}} />);
  expect(within(dialog).queryByRole("alert")).toBeNull();
  rejectMerge(new ApiFailure("not_mergeable", "Server refused.", 409));
  await waitFor(() => expect(within(dialog).getByRole("alert")).toHaveTextContent("Server refused."));
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
});

it("closes Review without fetching detail for replacement PR #8", async () => {
  useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "proj" } as never } });
  const detail = vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: "abc", pull: pull(7) } as never);
  setReposApi(createReposMock());
  const user = userEvent.setup();
  const { rerender } = render(<RepoGitMenu threadId="thread-1" repo={withPull()} onChanged={() => {}} />);
  await openMenu(user);
  await user.click(screen.getByRole("menuitem", { name: "Review…" }));
  await screen.findByRole("dialog", { name: "Review pull request #7 in orbyn-planner" });
  rerender(<RepoGitMenu threadId="thread-1" repo={withPull("open", 8)} onChanged={() => {}} />);
  expect(screen.queryByRole("dialog", { name: /Review pull request/ })).toBeNull();
  expect(detail.mock.calls.every(([, num]) => num === 7)).toBe(true);
});

it("invalidates pending merge confirmation if repository trust is revoked", async () => {
  const { rerender, user, dialog, merge } = await openMergeFor();
  rerender(<RepoGitMenu threadId="thread-1" repo={{ ...withPull(), trusted: false }} onChanged={() => {}} />);
  expect(within(dialog).getByRole("alert")).toHaveTextContent(/no longer trusted/);
  expect(within(dialog).getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
  expect(within(dialog).getByRole("button", { name: "Merge" })).toBeDisabled();
  await user.click(within(dialog).getByRole("button", { name: "Merge" }));
  expect(merge).not.toHaveBeenCalled();
});
