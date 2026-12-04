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

describe("the page's tabs and checks", () => {
  const failed = (): PullCheck[] => [
    check("lint", "pass"),
    check("unit", "pass"),
    { ...check("e2e (macOS)", "fail"), url: "https://example.com/log", description: "login ignores unsafe next values" },
    check("e2e (Linux)", "pass"),
  ];
  const failing = { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e (macOS)"] };

  it("pull-detail: the pull request opens as a page with five tabs, a side column of status, the checks and Merge, and Merge waits while checks run", async () => {
    vi.mocked(pullsApi.checks).mockResolvedValue([
      check("lint", "pass"),
      check("unit", "pass"),
      check("build", "pass"),
      check("e2e (macOS)", "pass"),
      check("e2e (Linux)", "pending"),
      check("e2e (Windows)", "pending"),
    ]);
    vi.mocked(pullsApi.conversation).mockResolvedValue({
      comments: [],
      threads: [
        { id: "th-pull-detail", resolved: false, path: "auth/redirect.ts", line: 16, comments: [{ id: "c-pull-detail", kind: "review", author: "sam", body: "Should this reject //evil.com ?", created_at: null, path: "auth/redirect.ts", line: 16 }] },
      ],
    });
    details({ comment_count: 2, requested_reviewers: [{ name: "me", kind: "user" }] });
    await show(detail({ review_state: "review_required", checks_state: "pending", checks: { total: 6, passing: 4, failing: 0, running: 2, failing_names: [] } }, "mergeable", { reviewers: ["me"] }));
    expect(screen.getByRole("heading", { name: "Return to the page people came from" })).toBeInTheDocument();
    expect(document.querySelector(".pull-sub")).toHaveTextContent("#142 · orbyn-engineering");
    expect(screen.getByRole("link", { name: "Open on GitHub" })).toBeInTheDocument();
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Summary", "Guide", "Conversation · 2", "Files changed · 2", "Checks · 6"]);
    expect(row("Status")).toHaveTextContent("Open");
    expect(row("Branch")).toHaveTextContent("fix/login → main");
    expect(row("Review")).toHaveTextContent("Requested from you");
    expect(row("Conflicts")).toHaveTextContent("None");
    const head = screen.getByText("Checks", { selector: ".pull-checks-card .pull-kv > span" }).nextElementSibling as HTMLElement;
    expect(head).toHaveTextContent("4 of 6 done");
    expect(screen.getByRole("button", { name: /Squash and merge/ })).toBeInTheDocument();
    expect(merge()).toBeDisabled();
    expect(screen.getByText("Checks are still running.")).toBeInTheDocument();
    // A reviewer's line comment is a thread in Conversation with Reply and Resolve; the side column stays.
    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    const thread = document.querySelector(".pull-thread") as HTMLElement;
    expect(thread).toHaveTextContent("auth/redirect.ts:16");
    expect(thread).toHaveTextContent("Should this reject //evil.com ?");
    expect(within(thread).getByRole("button", { name: "Reply" })).toBeInTheDocument();
    expect(within(thread).getByRole("button", { name: "Resolve" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Leave a comment" })).toBeInTheDocument();
    // The frame's Planned "Send to a new thread" is not drawn.
    expect(screen.queryByRole("button", { name: "Send to a new thread" })).toBeNull();
    expect(document.querySelector(".pull-side")).toHaveTextContent("Squash and merge");
  });

  it("pr-detail-checks: a failed check shows the count above the Checks tab, lists every job with its state and a link to its log, and blocks Merge", async () => {
    vi.mocked(pullsApi.checks).mockResolvedValue(failed());
    await show(detail({ checks_state: "fail", checks: failing }));
    fireEvent.click(screen.getByRole("tab", { name: /^Checks/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByRole("tab", { name: "Checks · 4" })).toHaveAttribute("aria-selected", "true");
    expect(banner()).toHaveTextContent("1 check failed");
    expect(banner()).toHaveAttribute("data-tone", "err");
    const list = document.querySelector(".pull-checks") as HTMLElement;
    expect([...list.querySelectorAll("li > span")].map((one) => one.textContent)).toEqual(["lint", "unit", "e2e (macOS)", "e2e (Linux)"]);
    expect(within(list).getByRole("link", { name: "Open e2e (macOS)" })).toHaveAttribute("href", "https://example.com/log");
    expect(list).toHaveTextContent("login ignores unsafe next values");
    // The side card: the count, then each job with how it ended.
    const side = document.querySelector(".pull-checks-card") as HTMLElement;
    expect(side.querySelector(".pull-kv")).toHaveTextContent("Checks1 failed");
    expect([...side.querySelectorAll(".pull-check-name")].map((one) => [one.textContent, one.closest(".pull-kv")?.querySelector("b")?.textContent])).toEqual([
      ["lint", "Passed"],
      ["unit", "Passed"],
      ["e2e (macOS)", "Failed"],
      ["e2e (Linux)", "Passed"],
    ]);
    expect(merge()).toBeDisabled();
    // Planned in the frame and not drawn: Re-run, Fix in a thread and the log pane.
    for (const name of ["Re-run", "Fix in a thread"]) expect(screen.queryByRole("button", { name })).toBeNull();
  });

  it("pr-phone-detail: a failed check leads and names only the check, then Review, Conflicts, Branch and the checks; a ready pull request ends in the merge row", async () => {
    vi.mocked(pullsApi.checks).mockResolvedValue(failed());
    await show(detail({ checks_state: "fail", checks: failing }));
    const lead = banner()!;
    expect(lead).toHaveTextContent("e2e (macOS) failed");
    expect(within(lead).getByRole("link", { name: "View log" })).toHaveAttribute("href", "https://example.com/log");
    expect(row("Review")).toHaveTextContent("Requested from @sam");
    expect(row("Conflicts")).toHaveTextContent("None");
    expect(row("Branch")).toHaveTextContent("fix/login → main");
    expect(screen.getByText("Checks", { selector: ".pull-checks-card .pull-kv > span" }).nextElementSibling).toHaveTextContent("1 failed");
    expect(screen.queryByRole("button", { name: "Fix in a thread" })).toBeNull();
    cleanup();
    vi.mocked(pullsApi.checks).mockResolvedValue(allPassed);
    details({ approval_count: 1 });
    await show(detail({ review_state: "approved" }));
    expect(banner()).toHaveTextContent("1 approval. Checks passed and there are no conflicts.");
    expect(document.querySelector(".pull-summary")).toHaveTextContent("Login now returns people to the page they came from");
    expect([...document.querySelectorAll(".pull-check-name")].map((one) => [one.textContent, one.closest(".pull-kv")?.querySelector("b")?.textContent])).toEqual([
      ["lint", "Passed"],
      ["unit", "Passed"],
      ["e2e (macOS)", "Passed"],
      ["e2e (Linux)", "Passed"],
    ]);
    expect(screen.getByRole("button", { name: /Squash and merge/ })).toBeInTheDocument();
    expect(merge()).toBeEnabled();
  });
});
