import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullCheck, PullRequestDetail } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { PullDetail } from "./PullDetail";

const pull = (over: Record<string, unknown> = {}): PullRequestDetail["pull"] =>
  ({
    number: 142,
    title: "Return to the page people came from",
    url: "https://github.com/o/r/pull/142",
    state: "open",
    head: "fix/login",
    base: "main",
    author: "riley",
    draft: false,
    updated_at: null,
    labels: [],
    review_state: null,
    checks_state: "pass",
    checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
    ...over,
  }) as PullRequestDetail["pull"];

const detail = (over: Record<string, unknown> = {}, mergeable = "mergeable", more: Record<string, unknown> = {}): PullRequestDetail =>
  ({
    pull: pull(over),
    body: "Login now returns people to the page they came from when next points inside the app, and to / otherwise.",
    checks: [],
    comments: [],
    mergeable,
    reviewers: ["sam"],
    head_sha: "abc",
    base_sha: "def",
    additions: 4,
    deletions: 3,
    changed_files: 2,
    maintainer_can_modify: null,
    auto_merge: false,
    ...more,
  }) as PullRequestDetail;

const check = (name: string, state: PullCheck["state"]): PullCheck => ({ name, state, url: null, workflow: null, description: null });
const allPassed = [check("lint", "pass"), check("unit", "pass"), check("e2e (macOS)", "pass"), check("e2e (Linux)", "pass")];

const show = async (response: PullRequestDetail) => {
  vi.mocked(pullsApi.detail).mockImplementation(() => Promise.resolve(response));
  render(<PullDetail layout="page" projectId="p" number={142} />);
  // The detail loads first, then the extras read for its revision.
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
};

const details = (over: Record<string, unknown> = {}) =>
  vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, comment_count: 3, ...over }], paused: [] } as never);

beforeEach(() => {
  vi.useFakeTimers();
  useConnection.setState({ offline: false, serviceDown: false });
  useWorkspace.setState({ projects: { status: "ready", data: [{ id: "p", name: "orbyn-engineering", path: "/a" }], error: null } } as never);
  vi.spyOn(pullsApi, "detail");
  vi.spyOn(pullsApi, "checks").mockResolvedValue(allPassed);
  vi.spyOn(pullsApi, "breakdown").mockResolvedValue({ files: 2n, added: 0n, modified: 2n, deleted: 0n, renamed: 0n, additions: 4n, deletions: 3n });
  vi.spyOn(pullsApi, "linkedThreads").mockResolvedValue([]);
  vi.spyOn(pullsApi, "files").mockResolvedValue([
    { path: "auth/redirect.ts", previous_path: null, status: "modified", additions: 2, deletions: 1, patch: null, viewed: false, viewed_synced: false },
    { path: "auth/redirect.test.ts", previous_path: null, status: "modified", additions: 2, deletions: 2, patch: null, viewed: false, viewed_synced: false },
  ]);
  vi.spyOn(pullsApi, "details").mockResolvedValue({ details: [{ project_id: "p", number: 142, comment_count: 3 }], paused: [] } as never);
  vi.spyOn(pullsApi, "forges").mockResolvedValue([{ id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: true, enabled: true, accounts: ["me"], viewer: "me", problem: null }]);
  vi.spyOn(pullsApi, "stack").mockResolvedValue({ layers: [], position: 0 } as never);
  vi.spyOn(pullsApi, "reviewerCandidates").mockResolvedValue([]);
  vi.spyOn(pullsApi, "labelCandidates").mockResolvedValue([]);
  vi.spyOn(pullsApi, "update").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "mergeMethodSetting").mockResolvedValue(null);
  vi.spyOn(pullsApi, "conversation").mockResolvedValue({ comments: [], threads: [] });
  vi.spyOn(pullsApi, "timeline").mockResolvedValue([1, 2, 3].map((id) => ({ id: String(id), kind: "commented", actor: "sam", created_at: null, text: `Comment ${id}` })) as never);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const merge = () => screen.getByRole("button", { name: /^Merge$/ });
const row = (name: string) => screen.getByText(name).nextElementSibling as HTMLElement;
const banner = () => document.querySelector(".pulls-banner") as HTMLElement | null;

describe("the page's states", () => {
  it("pr-detail-cards: the Summary tab draws the description, the files, the status card with the base branch as plain text, the thread, the checks, reviewers and labels", async () => {
    vi.mocked(pullsApi.linkedThreads).mockResolvedValue([
      { id: "t9", project_id: "p", title: "Fix login redirect", engine: "claude", worktree: null, active_run: null, last_run_state: "completed", updated_at: new Date().toISOString() } as never,
    ]);
    details({ approval_count: 1 });
    await show({ ...detail({ review_state: "approved", labels: ["bug", "auth"] }, "mergeable", { reviewers: ["riley", "sam"] }) });
    // Head: the title, the number line with the project, the state pill, the forge link and the actions menu.
    expect(screen.getByRole("heading", { name: "Return to the page people came from" })).toBeInTheDocument();
    expect(document.querySelector(".pull-sub")).toHaveTextContent("#142 · orbyn-engineering");
    expect(document.querySelector(".pull-sub")).toHaveTextContent("Open");
    expect(screen.getByRole("link", { name: "Open on GitHub" })).toHaveAttribute("href", "https://github.com/o/r/pull/142");
    expect(screen.getByRole("button", { name: "More actions" })).toBeInTheDocument();
    expect(banner()).toHaveTextContent("1 approval. Checks passed and there are no conflicts.");
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Summary", "Guide", "Conversation · 3", "Files changed · 2", "Checks · 4"]);
    // The Summary card, with its edit control.
    const summary = document.querySelector(".pull-summary") as HTMLElement;
    expect(summary.querySelector("b")).toHaveTextContent("Summary");
    expect(summary).toHaveTextContent("Login now returns people to the page they came from when next points inside the app, and to / otherwise.");
    expect(within(summary).getByRole("button", { name: "Edit description" })).toBeInTheDocument();
    // The files card: totals and each file.
    const files = document.querySelector(".pull-files-card") as HTMLElement;
    expect(files).toHaveTextContent("Files changed+4 −3");
    expect(files).toHaveTextContent("auth/redirect.ts+2 −1");
    expect(files).toHaveTextContent("auth/redirect.test.ts+2 −2");
    // The status card: the base branch is text, never a field.
    expect(row("Status")).toHaveTextContent("Open");
    expect(row("Branch")).toHaveTextContent("fix/login → main");
    expect(document.querySelector(".pull-status input")).toBeNull();
    expect(row("Review")).toHaveTextContent("1 approval");
    expect(row("Conflicts")).toHaveTextContent("None");
    expect(screen.getByRole("link", { name: /Fix login redirect/ })).toBeInTheDocument();
    expect(row("Checks")).toHaveTextContent("Passed");
    expect(screen.getByRole("button", { name: /Squash and merge/ })).toBeInTheDocument();
    expect(merge()).toBeEnabled();
    expect(document.querySelector(".pull-merge-hint")).toHaveTextContent("1 approval · No conflicts");
    // Reviewers and labels cards: what is set, and a button that changes it (the frame names them Request a review and Add a label).
    const reviewers = screen.getByText("Reviewers").closest(".pull-people") as HTMLElement;
    expect(within(reviewers).getByText("riley")).toBeInTheDocument();
    expect(within(reviewers).getByText("sam")).toBeInTheDocument();
    expect(within(reviewers).getByRole("button", { name: "Change reviewers" })).toBeInTheDocument();
    const labels = screen.getByText("Labels").closest(".pull-people") as HTMLElement;
    expect(within(labels).getByText("bug")).toBeInTheDocument();
    expect(within(labels).getByText("auth")).toBeInTheDocument();
    expect(within(labels).getByRole("button", { name: "Change labels" })).toBeInTheDocument();
  });

  it("pr-detail-running: running checks say 2 of 4 done with a bar, each job its state, and Merge waits with the reason under it", async () => {
    vi.mocked(pullsApi.checks).mockResolvedValue([check("lint", "pass"), check("unit", "pass"), check("e2e (macOS)", "pending"), check("e2e (Linux)", "pending")]);
    await show(detail({ checks_state: "pending", checks: { total: 4, passing: 2, failing: 0, running: 2, failing_names: [] } }));
    expect(banner()).toBeNull();
    expect(row("Status")).toHaveTextContent("Open");
    expect(row("Branch")).toHaveTextContent("fix/login → main");
    expect(row("Review")).toHaveTextContent("Requested from @sam");
    expect(row("Conflicts")).toHaveTextContent("None");
    const head = screen.getByText("Checks", { selector: ".pull-checks-card .pull-kv > span" }).nextElementSibling as HTMLElement;
    expect(head).toHaveTextContent("2 of 4 done");
    expect(head).toHaveAttribute("data-tone", "blue");
    expect(document.querySelector(".pull-prog i")).toHaveStyle({ width: "50%" });
    const names = [...document.querySelectorAll(".pull-check-name")].map((one) => [one.textContent, one.closest(".pull-kv")?.querySelector("b")?.textContent]);
    // The frame writes Running and Queued; the app says running for any job that has not finished.
    expect(names).toEqual([["lint", "Passed"], ["unit", "Passed"], ["e2e (macOS)", "running"], ["e2e (Linux)", "running"]]);
    expect(document.querySelectorAll(".pull-check-name .pull-spin")).toHaveLength(2);
    expect(merge()).toBeDisabled();
    expect(screen.getByText("Checks are still running.")).toBeInTheDocument();
  });

  it("pr-detail-review: a review asked of the person says so in the banner with Approve and Request changes, and Merge waits for an approval", async () => {
    details({ requested_reviewers: [{ name: "me", kind: "user" }] });
    await show(detail({ review_state: "review_required" }, "mergeable", { reviewers: ["me"] }));
    expect(banner()).toHaveTextContent("Your review is requested");
    expect(banner()).toHaveAttribute("data-tone", "warn");
    expect(within(banner()!).getByRole("button", { name: "Approve" })).toBeEnabled();
    expect(within(banner()!).getByRole("button", { name: "Request changes" })).toBeEnabled();
    expect(row("Review")).toHaveTextContent("Requested from you");
    expect(row("Review")).toHaveAttribute("data-tone", "warn");
    expect(row("Conflicts")).toHaveTextContent("None");
    expect(screen.getByText("Merge needs an approval.")).toBeInTheDocument();
    expect(merge()).toBeDisabled();
  });

  it("pr-detail-approved: an approved pull request with passing checks says so, reads 1 approval, and Merge is ready with the approval count under it", async () => {
    details({ approval_count: 1 });
    await show(detail({ review_state: "approved" }));
    expect(banner()).toHaveTextContent("1 approval. Checks passed and there are no conflicts.");
    expect(row("Status")).toHaveTextContent("Open");
    expect(row("Review")).toHaveTextContent("1 approval");
    expect(row("Conflicts")).toHaveTextContent("None");
    expect(row("Checks")).toHaveTextContent("Passed");
    expect([...document.querySelectorAll(".pull-check-name")].map((one) => one.textContent)).toEqual(["lint", "unit", "e2e (macOS)", "e2e (Linux)"]);
    expect(screen.getByRole("button", { name: /Squash and merge/ })).toBeInTheDocument();
    expect(merge()).toBeEnabled();
    expect(document.querySelector(".pull-merge-hint")).toHaveTextContent("1 approval · No conflicts");
  });

  it("pr-detail-merged: a merged pull request says where it merged, offers Delete branch, has no Merge row, and says nothing is left to do", async () => {
    details({ approval_count: 1 });
    await show(detail({ state: "merged", review_state: "approved" }));
    expect(banner()).toHaveTextContent("Merged into main.");
    expect(within(banner()!).getByRole("button", { name: "Delete branch" })).toBeInTheDocument();
    expect(document.querySelector(".pull-sub")).toHaveTextContent("Merged");
    expect(row("Status")).toHaveTextContent("Merged");
    expect(row("Branch")).toHaveTextContent("fix/login → main");
    expect(row("Review")).toHaveTextContent("1 approval");
    expect(row("Conflicts")).toHaveTextContent("None");
    expect(screen.queryByRole("button", { name: /^Merge$/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Squash and merge/ })).toBeNull();
    expect(screen.getByText("Nothing left to do on GitHub.")).toBeInTheDocument();
    // Delete branch asks first.
    fireEvent.click(within(banner()!).getByRole("button", { name: "Delete branch" }));
    expect(screen.getByRole("dialog", { name: "Delete the branch?", hidden: true })).toBeInTheDocument();
    expect(pullsApi.action).not.toHaveBeenCalled();
  });

  it("pr-detail-closed: a closed pull request says it closed without merging, offers Reopen, and Merge says to reopen first", async () => {
    details({ approval_count: 1 });
    await show(detail({ state: "closed", review_state: "approved" }));
    // The frame adds how long ago it closed; the app does not.
    expect(banner()).toHaveTextContent("Closed without merging.");
    expect(document.querySelector(".pull-sub")).toHaveTextContent("Closed");
    expect(row("Status")).toHaveTextContent("Closed");
    expect(row("Review")).toHaveTextContent("1 approval");
    expect(screen.getByText("Reopen to merge it.")).toBeInTheDocument();
    expect(merge()).toBeDisabled();
    fireEvent.click(within(banner()!).getByRole("button", { name: "Reopen" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "reopen");
  });

  it("pr-detail-error: when the first read fails the page keeps its title bar and says Couldn't load details. with Try again, and nothing else", async () => {
    vi.mocked(pullsApi.detail).mockRejectedValue(new ApiFailure("bad_gateway", "GitHub did not answer.", 502));
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByRole("heading", { name: "Pull request #142" })).toBeInTheDocument();
    expect(document.querySelector(".pull-sub")).toHaveTextContent("#142 · orbyn-engineering");
    expect(screen.getByText("Couldn’t load details.")).toBeInTheDocument();
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
    // The frame says Can't reach GitHub, names the pull request, and offers Copy details; the app draws none of these.
    expect(screen.queryByText("Can’t reach GitHub")).toBeNull();
    expect(screen.queryByRole("button", { name: /Copy details/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    const reads = vi.mocked(pullsApi.detail).mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(vi.mocked(pullsApi.detail).mock.calls.length).toBeGreaterThan(reads);
  });

  it("pr-detail-conversation: the Conversation tab lists every entry of the activity, offers a comment box and Approve and Request changes, and keeps the side column", async () => {
    await show(detail());
    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByRole("tab", { name: "Conversation · 3" })).toHaveAttribute("aria-selected", "true");
    const entries = [...document.querySelectorAll(".pull-timeline li")].map((one) => one.textContent);
    expect(entries).toEqual(["sam Comment 1", "sam Comment 2", "sam Comment 3"]);
    expect(screen.getByRole("heading", { name: "Conversation" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Leave a comment" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Comment" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Request changes" })).toBeDisabled();
    const side = document.querySelector(".pull-side") as HTMLElement;
    expect(within(side).getByText("Status")).toBeInTheDocument();
    expect(within(side).getByText("Squash and merge")).toBeInTheDocument();
  });
});
