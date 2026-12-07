import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullCheck, PullRequestDetail, Thread } from "../../../api/types";
import { forgetKept } from "../../../lib/keptData";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { setViewportWidth } from "../../../test-support";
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
    // Fix in a thread is drawn on the failing check; Re-run requires a workflow run URL (not drawn for example.com/log) and the log pane stays unplanned.
    expect(within(list).getByRole("button", { name: "Fix in a thread" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Re-run" })).toBeNull();
  });

  it("pr-detail-checks: opens inline check log pane for failed workflow runs, copies log, and toggles files between Unified and Split", async () => {
    vi.mocked(pullsApi.checks).mockResolvedValue([
      check("lint", "pass"),
      { ...check("e2e (macOS)", "fail"), url: "https://github.com/o/r/actions/runs/555", description: "login ignores unsafe next values" },
    ]);
    vi.mocked(pullsApi.files).mockResolvedValue([
      {
        path: "auth/redirect.ts",
        previous_path: null,
        status: "modified",
        additions: 1,
        deletions: 1,
        patch: "@@ -1,3 +1,3 @@\n const a = 1\n-old\n+new\n return a",
        viewed: false,
        viewed_synced: false,
      },
    ]);
    const checkLog = vi.spyOn(pullsApi, "checkLog").mockResolvedValue({ check: "e2e (macOS)", log: "Assertion failed at line 12" });
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    useUi.setState({ toasts: [] });

    await show(detail({ checks_state: "fail", checks: { total: 2, passing: 1, failing: 1, running: 0, failing_names: ["e2e (macOS)"] } }));
    fireEvent.click(screen.getByRole("tab", { name: /^Checks/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(checkLog).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "View log" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(checkLog).toHaveBeenCalledWith("p", 142, "e2e (macOS)", expect.any(AbortSignal));
    expect(screen.getByLabelText("e2e (macOS) log")).toHaveTextContent("Assertion failed at line 12");

    fireEvent.click(screen.getByRole("button", { name: "Copy log" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(writeText).toHaveBeenCalledWith("Assertion failed at line 12");
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Log copied");

    fireEvent.click(screen.getByRole("button", { name: "Hide log" }));
    expect(screen.queryByLabelText("e2e (macOS) log")).toBeNull();

    fireEvent.click(screen.getByRole("tab", { name: /^Files changed/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    fireEvent.click(screen.getByRole("radio", { name: "Split" }));
    expect(screen.getByRole("table", { name: "Changes in auth/redirect.ts" })).toHaveClass("pull-patch-split");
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
    expect(within(lead).getByRole("button", { name: "Fix in a thread" })).toBeInTheDocument();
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

describe("linked threads and change breakdown frames", () => {
  const stageBreakdown = { files: 4n, added: 1n, modified: 2n, deleted: 0n, renamed: 1n, additions: 24n, deletions: 9n };
  const linkedThread = (id: string, title: string, over: Partial<Thread> = {}): Thread =>
    ({
      id,
      project_id: "p",
      title,
      engine: "claude",
      model: null,
      cwd: "/x",
      worktree: { path: "/x", branch: "fix/login", base: "main" },
      skill_profile: null,
      active_run: null,
      last_run_state: "completed",
      created_at: "2026-11-20T12:00:00Z",
      updated_at: new Date(Date.now() - 2 * 3_600_000 - 60_000).toISOString(),
      scratch: false,
      ...over,
    }) as unknown as Thread;
  const stageThreads = () => [
    linkedThread("t1", "Fix login redirect", { active_run: { state: "running" } as Thread["active_run"] }),
    linkedThread("t2", "Redirect tests", { engine: "codex" }),
    linkedThread("t3", "Try cookie-based redirect", {
      last_run_state: "failed",
      worktree: { path: "/x", branch: "fix/login-cookie", base: "main" },
    }),
  ];

  beforeEach(() => {
    window.location.hash = "";
    vi.mocked(pullsApi.files).mockResolvedValue([
      { path: "auth/redirect.ts", previous_path: null, status: "modified", additions: 10, deletions: 4, patch: null, viewed: false, viewed_synced: false },
      { path: "auth/redirect.test.ts", previous_path: null, status: "modified", additions: 6, deletions: 2, patch: null, viewed: false, viewed_synced: false },
      { path: "auth/returnTo.ts", previous_path: null, status: "added", additions: 5, deletions: 0, patch: null, viewed: false, viewed_synced: false },
      { path: "auth/session.ts", previous_path: "auth/old-session.ts", status: "renamed", additions: 3, deletions: 3, patch: null, viewed: false, viewed_synced: false },
    ]);
    useWorkspace.setState({
      engines: {
        status: "ready",
        data: [
          { id: "claude", name: "Claude Code" },
          { id: "codex", name: "Codex" },
        ],
        error: null,
      },
    } as never);
  });

  it("t3gap-linked-pr-detail: shows Change breakdown and Linked threads on Summary with every kind, line counts and thread state, and clicking a row opens the thread", async () => {
    vi.mocked(pullsApi.breakdown).mockResolvedValue(stageBreakdown);
    vi.mocked(pullsApi.linkedThreads).mockResolvedValue(stageThreads());
    await show(detail({}, "mergeable", { changed_files: 4 }));
    expect(screen.getByRole("heading", { name: "Return to the page people came from" })).toBeInTheDocument();
    expect(document.querySelector(".pull-sub")).toHaveTextContent("#142 · orbyn-engineering");
    expect(document.querySelector(".pull-sub")).toHaveTextContent("Open");
    expect(screen.getByRole("link", { name: "Open on GitHub" })).toHaveAttribute("href", "https://github.com/o/r/pull/142");
    expect(screen.getByRole("button", { name: "More actions" })).toBeInTheDocument();
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Summary", "Guide", "Conversation · 3", "Files changed · 4", "Checks · 4"]);
    expect(document.querySelector(".pull-summary")).toHaveTextContent("Login now returns people to the page they came from when next points inside the app, and to / otherwise.");

    const breakdown = document.querySelector(".pull-breakdown") as HTMLElement;
    expect(breakdown.closest(".pull-main")).not.toBeNull();
    expect(within(breakdown).getByText("Change breakdown")).toBeInTheDocument();
    expect([...breakdown.querySelectorAll(".pull-bar i")].map((el) => [el.getAttribute("data-kind"), (el as HTMLElement).style.width])).toEqual([
      ["added", "25%"],
      ["modified", "50%"],
      ["renamed", "25%"],
    ]);
    for (const [name, count] of [["Added", "1"], ["Modified", "2"], ["Deleted", "0"], ["Renamed", "1"]]) {
      expect(within(breakdown).getByText(name!).parentElement).toHaveTextContent(`${count}${name}`);
    }
    expect(within(breakdown).getByText("4 files")).toBeInTheDocument();
    expect(breakdown).toHaveTextContent("+24 −9 lines");

    expect(row("Status")).toHaveTextContent("Open");
    expect(row("Branch")).toHaveTextContent("fix/login → main");
    expect(row("Review")).toHaveTextContent("Requested from @sam");
    expect(row("Conflicts")).toHaveTextContent("None");

    const linked = document.querySelector(".pull-linked") as HTMLElement;
    expect(linked.closest(".pull-side")).not.toBeNull();
    expect(within(linked).getByText("Linked threads · 3")).toBeInTheDocument();
    const links = within(linked).getAllByRole("link");
    expect(links).toHaveLength(3);
    expect(within(links[0]!).getByText("Fix login redirect")).toBeInTheDocument();
    // The stage draws a Working spinner next to Running and an icon next to Failed; the app draws coloured text only.
    expect(within(links[0]!).getByText("Running")).toHaveAttribute("data-tone", "run");
    expect(links[0]!).toHaveTextContent("Claude Code · fix/login");
    expect(within(links[1]!).getByText("Redirect tests")).toBeInTheDocument();
    expect(within(links[1]!).getByText("2h")).toHaveAttribute("data-tone", "age");
    expect(links[1]!).toHaveTextContent("Codex · fix/login");
    expect(within(links[2]!).getByText("Try cookie-based redirect")).toBeInTheDocument();
    expect(within(links[2]!).getByText("Failed")).toHaveAttribute("data-tone", "fail");
    expect(links[2]!).toHaveTextContent("Claude Code · fix/login-cookie");

    fireEvent.click(links[1]!);
    expect(window.location.hash).toBe("#/threads/t2");
  });

  it("t3gap-linked-pr-detail-none: says No thread is linked to this pull request when none is linked, while Change breakdown stays intact", async () => {
    vi.mocked(pullsApi.breakdown).mockResolvedValue(stageBreakdown);
    vi.mocked(pullsApi.linkedThreads).mockResolvedValue([]);
    await show(detail({}, "mergeable", { changed_files: 4 }));
    const breakdown = document.querySelector(".pull-breakdown") as HTMLElement;
    expect(within(breakdown).getByText("Change breakdown")).toBeInTheDocument();
    expect(within(breakdown).getByText("4 files")).toBeInTheDocument();
    expect(breakdown).toHaveTextContent("+24 −9 lines");
    const linked = document.querySelector(".pull-linked") as HTMLElement;
    expect(within(linked).getByText("Linked threads")).toBeInTheDocument();
    expect(within(linked).queryByText(/Linked threads ·/)).toBeNull();
    expect(within(linked).getByText("No thread is linked to this pull request.")).toBeInTheDocument();
    expect(within(linked).queryAllByRole("link")).toHaveLength(0);
  });

  it("t3gap-linked-pr-detail-loading: keeps the Linked threads title and shows quiet static bars after 400 ms while loading", async () => {
    vi.mocked(pullsApi.breakdown).mockResolvedValue(stageBreakdown);
    vi.mocked(pullsApi.linkedThreads).mockReturnValue(new Promise(() => undefined));
    await show(detail({}, "mergeable", { changed_files: 4 }));
    const breakdown = document.querySelector(".pull-breakdown") as HTMLElement;
    expect(within(breakdown).getByText("4 files")).toBeInTheDocument();
    expect(breakdown).toHaveTextContent("+24 −9 lines");
    const linked = document.querySelector(".pull-linked") as HTMLElement;
    expect(within(linked).getByText("Linked threads")).toBeInTheDocument();
    expect(within(linked).queryByLabelText("Loading linked threads")).toBeNull();
    await act(async () => void (await vi.advanceTimersByTimeAsync(400)));
    const skeleton = within(linked).getByLabelText("Loading linked threads");
    expect(skeleton).toHaveAttribute("aria-busy", "true");
    expect(skeleton.querySelectorAll("span")).toHaveLength(2);
  });

  it("t3gap-linked-pr-detail-error: each card fails on its own with Retry while the rest of the page stays", async () => {
    vi.mocked(pullsApi.breakdown)
      .mockRejectedValueOnce(new ApiFailure("unexpected", "GitHub did not send the file list.", 502))
      .mockResolvedValue(stageBreakdown);
    vi.mocked(pullsApi.linkedThreads)
      .mockRejectedValueOnce(new ApiFailure("unexpected", "boom", 500))
      .mockResolvedValue(stageThreads());
    await show(detail({}, "mergeable", { changed_files: 4 }));

    expect(screen.getByRole("heading", { name: "Return to the page people came from" })).toBeInTheDocument();
    expect(row("Status")).toHaveTextContent("Open");
    expect(row("Branch")).toHaveTextContent("fix/login → main");
    expect(row("Review")).toHaveTextContent("Requested from @sam");
    expect(row("Conflicts")).toHaveTextContent("None");

    const breakdown = document.querySelector(".pull-breakdown") as HTMLElement;
    expect(within(breakdown).getByText("Change breakdown")).toBeInTheDocument();
    expect(within(breakdown).getByRole("alert")).toHaveTextContent("Can’t load the breakdown. GitHub did not send the file list.");
    const linked = document.querySelector(".pull-linked") as HTMLElement;
    expect(within(linked).getByText("Linked threads")).toBeInTheDocument();
    expect(within(linked).getByRole("alert")).toHaveTextContent("Can’t load the linked threads. Nothing is changed.");

    fireEvent.click(within(breakdown).getByRole("button", { name: "Retry" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(within(breakdown).getByText("4 files")).toBeInTheDocument();
    expect(within(linked).getByRole("alert")).toHaveTextContent("Can’t load the linked threads. Nothing is changed.");

    fireEvent.click(within(linked).getByRole("button", { name: "Retry" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(within(linked).getByText("Linked threads · 3")).toBeInTheDocument();
    expect(within(linked).getAllByRole("link")).toHaveLength(3);
  });

  it("t3gap-linked-pr-phone: renders Change breakdown and Linked threads below the tabs for both linked and unlinked pull requests", async () => {
    setViewportWidth(390);
    try {
      vi.mocked(pullsApi.breakdown).mockResolvedValue(stageBreakdown);
      vi.mocked(pullsApi.linkedThreads).mockResolvedValue(stageThreads());
      await show(detail({}, "mergeable", { changed_files: 4 }));
      expect(screen.getByRole("heading", { name: "Return to the page people came from" })).toBeInTheDocument();
      expect(document.querySelector(".pull-sub")).toHaveTextContent("#142 · orbyn-engineering");
      const tabs = document.querySelector(".pull-page-tabs") as HTMLElement;
      const body = document.querySelector(".pull-page-body") as HTMLElement;
      expect(tabs.compareDocumentPosition(body) & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0);
      const breakdown = within(body).getByText("Change breakdown").closest(".pull-breakdown") as HTMLElement;
      const linked = within(body).getByText("Linked threads · 3").closest(".pull-linked") as HTMLElement;
      expect(breakdown.compareDocumentPosition(linked) & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0);
      expect(within(breakdown).getByText("4 files")).toBeInTheDocument();
      expect(breakdown).toHaveTextContent("+24 −9 lines");
      expect(within(linked).getAllByRole("link")).toHaveLength(3);
      expect(within(linked).getByText("Fix login redirect")).toBeInTheDocument();
      expect(within(linked).getByText("Redirect tests")).toBeInTheDocument();
      expect(within(linked).getByText("Try cookie-based redirect")).toBeInTheDocument();

      cleanup();
      forgetKept();
      vi.mocked(pullsApi.linkedThreads).mockResolvedValue([]);
      await show(detail({}, "mergeable", { changed_files: 4 }));
      const breakdownNone = document.querySelector(".pull-breakdown") as HTMLElement;
      const linkedNone = document.querySelector(".pull-linked") as HTMLElement;
      expect(within(breakdownNone).getByText("4 files")).toBeInTheDocument();
      expect(breakdownNone).toHaveTextContent("+24 −9 lines");
      expect(within(linkedNone).getByText("Linked threads")).toBeInTheDocument();
      expect(within(linkedNone).getByText("No thread is linked to this pull request.")).toBeInTheDocument();
    } finally {
      setViewportWidth(1400);
    }
  });
});

describe("fluid layout, branch overflow containment, and rounded scroll frames", () => {
  it("wraps long branch names inside the Status card with a full-branch title and CSS containment", async () => {
    const longHead = "dependabot/npm_and_yarn/web/minimatch-11.0.10";
    await show(detail({ head: longHead, base: "main" }));
    const branchValue = row("Branch");
    expect(branchValue).toHaveTextContent(`${longHead} → main`);
    const mono = branchValue.querySelector(".pull-mono") as HTMLElement;
    expect(mono).not.toBeNull();
    expect(mono).toHaveAttribute("title", `${longHead} → main`);

    const pullsCss = readFileSync(join(process.cwd(), "src/features/pulls/pulls.css"), "utf8");
    expect(pullsCss).toMatch(/\.pull-kv b\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-wrap:\s*anywhere;[^}]*word-break:\s*break-word;/s);
    const monoRule = /\.pull-page \.pull-kv \.pull-mono\s*\{([^}]*)\}/.exec(pullsCss)?.[1] ?? "";
    expect(monoRule).toContain("min-width: 0;");
    expect(monoRule).toContain("max-width: 100%;");
    expect(monoRule).toContain("overflow-wrap: anywhere;");
    expect(monoRule).toContain("word-break: break-word;");
    expect(monoRule).not.toContain("white-space: nowrap");
  });

  it("uses full-width fluid layout on Pull requests and clips rounded scrollable containers", () => {
    const pullsCss = readFileSync(join(process.cwd(), "src/features/pulls/pulls.css"), "utf8");
    const toolbarCss = readFileSync(join(process.cwd(), "src/features/pulls/pullsToolbar.css"), "utf8");
    expect(pullsCss).not.toMatch(/max-width:\s*1080px/);
    expect(pullsCss).not.toMatch(/width:\s*min\(1024px/);
    expect(toolbarCss).not.toMatch(/max-width:\s*1080px/);

    expect(pullsCss).toMatch(/\.pull-check-log-frame\s*\{[^}]*overflow:\s*hidden;[^}]*border-radius:\s*var\(--radius-md\);/s);
    const logRule = /\.pull-check-log\s*\{([^}]*)\}/.exec(pullsCss)?.[1] ?? "";
    expect(logRule).toContain("overflow: auto;");
    expect(logRule).not.toContain("border-radius:");
    expect(pullsCss).toMatch(/\.pull-patch-split\s*\{[^}]*overflow:\s*hidden;[^}]*border-radius:\s*var\(--radius-md\);/s);
    expect(toolbarCss).toMatch(/\.pulls-pop::-webkit-scrollbar-track\s*\{[^}]*margin-block:\s*8px;/s);
  });
});
