import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../../mock/repos";
import { api } from "../../../../api/client";
import { pullsApi } from "../../../../api/pulls";
import type { FileDiff } from "../../../../api/types";
import type { PullRequest } from "../../../../generated/PullRequest";
import type { ResolvedForgeIdentity } from "../../../../generated/ResolvedForgeIdentity";
import { useWorkspace } from "../../../../product/state/workspace";
import { chooseRepo, setReposApi, type ThreadRepo } from "../../../repos";
import { DiffPanel } from "../DiffPanel";

const file = (path: string): FileDiff => ({ path, status: "modified", additions: 1, deletions: 0, patch: `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -1 +1,2 @@\n x\n+y\n` });
const READY: ResolvedForgeIdentity = { provider: "github", host: "github.com", repository: "team/p", account: "red", rule_scope: "repository", rule_target: "team/p", rule_label: "repository rule", status: "ready", available_accounts: ["red"], problem: null, origin_id: "origin-1" };
const prA: PullRequest = { number: 7n, title: "PR A", url: "https://github.com/o/a/pull/7", state: "open", head: "task/a", base: "main", author: null, draft: false, updated_at: null, labels: [], review_state: null, checks_state: null };
const abp: ThreadRepo[] = [
  { repo_id: "A", name: "Repo A", branch: "task/a", base_branch: "main", added: 1, deleted: 0, trusted: true, files: ["a.ts"], pull_request: prA },
  { repo_id: "B", name: "Repo B", branch: "task/b", base_branch: "main", added: 0, deleted: 0, trusted: true, files: [] },
  { repo_id: "P", name: "Repo P", branch: "task/p", base_branch: "trunk", added: 1, deleted: 0, trusted: true, files: ["p.ts"] },
];

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.setAttribute("open", ""); };
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "P", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "task/a", base: "main" } } as never } });
});
afterEach(() => { chooseRepo("t", null); setReposApi(null); vi.restoreAllMocks(); });

it("UX-833 routes Changes diff, RepoGitMenu push/review, commit scope, and Create PR accurately for A, B, P", async () => {
  const user = userEvent.setup();
  const mock = createReposMock({ threads: { t: abp } });
  setReposApi(mock);
  const diff = vi.spyOn(api, "diff").mockImplementation(async (_t, _s, _sc, repoId) => (repoId === undefined ? [file("a.ts")] : repoId === "P" ? [file("p.ts")] : []));
  vi.spyOn(api, "turnTotals").mockResolvedValue([]);
  vi.spyOn(api, "checkpoints").mockResolvedValue([]);
  vi.spyOn(api, "jjStatus").mockResolvedValue(null);
  const commits = vi.spyOn(api, "commits").mockImplementation(async (_t, _s, repoId) => [{ sha: repoId === "P" ? "ppp1111" : "aaa1111", subject: repoId ?? "A", author: "Ada", date: "2026-11-20T10:00:00Z" }]);
  const branches = vi.spyOn(api, "branches").mockResolvedValue([{ name: "task/p", current: true, remote: false }, { name: "trunk", current: false, remote: false }] as never);
  vi.spyOn(api, "projectForgeIdentity").mockResolvedValue(READY);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  const detail = vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: "abc", pull: prA } as never);
  const review = vi.spyOn(pullsApi, "threadReview").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue([]);
  const action = vi.spyOn(api, "gitAction").mockResolvedValue({ phases: [] } as never);

  render(<DiffPanel threadId="t" />);
  expect(within(await screen.findByRole("group", { name: "Repo A changes" })).getByRole("button", { name: /a\.ts/ })).toBeVisible();
  expect(within(await screen.findByRole("group", { name: "Repo P changes" })).getByRole("button", { name: /p\.ts/ })).toBeVisible();
  expect(new Set(diff.mock.calls.filter((c) => c[2] === "worktree").map((c) => c[3] ?? null))).toEqual(new Set([null, "B", "P"]));

  // F4: RepoGitMenu on P pushes with "P"; Review… on position-0 A reads detail with "A" and submits threadReview with undefined.
  await user.click(screen.getByRole("button", { name: "Git actions for Repo P" }));
  await user.click(screen.getByRole("menuitem", { name: "Push" }));
  await waitFor(() => expect(mock.writes).toContain("thread-git:t:P:push"));
  await user.click(screen.getByRole("button", { name: "Git actions for Repo A" }));
  await user.click(screen.getByRole("menuitem", { name: "Review…" }));
  await waitFor(() => expect(detail).toHaveBeenCalledWith("P", 7, expect.any(AbortSignal), undefined, true, "A"));
  await user.click(await screen.findByRole("button", { name: "Submit review" }));
  await waitFor(() => expect(review).toHaveBeenCalledWith("t", 7, "approve", "", undefined, "abc"));

  // Commit scope + Create PR on P sends explicit repo_id "P".
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Commit" }));
  await waitFor(() => expect(commits).toHaveBeenCalledWith("t", expect.any(AbortSignal)));
  await user.click(await screen.findByRole("button", { name: "Repository: Repo A" }));
  await user.click(await screen.findByRole("menuitemradio", { name: "Repo P" }));
  await waitFor(() => expect(commits).toHaveBeenCalledWith("t", expect.any(AbortSignal), "P"));
  await waitFor(() => expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), "commit&sha=ppp1111", "P"));
  await user.click(await screen.findByRole("button", { name: "Create pull request" }));
  const dialog = await screen.findByRole("dialog", { name: "Create pull request", hidden: true });
  expect(within(dialog).getByText("Acts on Repo P only.")).toBeVisible();
  await waitFor(() => expect(branches.mock.calls.some((call) => call[2] === "P")).toBe(true));
  const submit = within(dialog).getByRole("button", { name: "Create pull request" });
  await waitFor(() => expect(submit).toBeEnabled());
  await user.click(submit);
  await waitFor(() => expect(action).toHaveBeenCalledWith("t", expect.objectContaining({ push: true, repo_id: "P" })));
});
