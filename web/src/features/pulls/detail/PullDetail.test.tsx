import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pullsApi } from "../../../api/pulls";
import { api, ApiFailure } from "../../../api/client";
import { dataChanged } from "../../../api/shell";
import { COALESCE_MS, startDataRefresh } from "../../../lib/dataRefresh";
import type { PullCheck, PullRequestDetail } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { setRunLinkClient } from "../../crew";
import { resetMergeOptions } from "../model/mergeOptions";
import { PullDetail } from "./PullDetail";
import { PullRepoScope } from "./pullRepo";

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

const detail = (over: Record<string, unknown> = {}, mergeable = "mergeable"): PullRequestDetail =>
  ({
    pull: pull(over),
    body: "Login now returns people back.",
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
  }) as PullRequestDetail;

const checks: PullCheck[] = [
  { name: "lint", state: "pass", url: null, workflow: null, description: null },
  { name: "e2e (macOS)", state: "fail", url: "https://example.com/log", workflow: null, description: "login ignores unsafe next values" },
];

const show = async (response: PullRequestDetail | Promise<PullRequestDetail>) => {
  vi.mocked(pullsApi.detail).mockImplementation(() => Promise.resolve(response));
  render(<PullDetail layout="page" projectId="p" number={142} />);
  // The detail loads first, then the extras read for its revision.
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
};

/** The page opened the way the list's Crew run marker opens it: on the Run tab. */
const showOnRun = async (response: PullRequestDetail = detail()) => {
  vi.mocked(pullsApi.detail).mockImplementation(() => Promise.resolve(response));
  render(<PullDetail layout="page" projectId="p" number={142} initialTab="run" />);
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
};

/** The run link read names a run; the Run page's own read has no service here, which is not what these tests are about. */
const runLinkRead = () =>
  vi.fn((input: unknown) =>
    String(input).includes("/api/crew/flow/run-link")
      ? Promise.resolve(new Response(JSON.stringify({ task: "task-redirect" }), { status: 200 }))
      : Promise.resolve(new Response(JSON.stringify({ code: "not_found", message: "no run read here" }), { status: 404 })),
  );

beforeEach(() => {
  vi.useFakeTimers();
  useConnection.setState({ offline: false, serviceDown: false });
  vi.spyOn(pullsApi, "detail");
  vi.spyOn(pullsApi, "checks").mockResolvedValue(checks);
  vi.spyOn(pullsApi, "breakdown").mockResolvedValue({ files: 1n, added: 1n, modified: 0n, deleted: 0n, renamed: 0n, additions: 3n, deletions: 0n });
  vi.spyOn(pullsApi, "linkedThreads").mockResolvedValue([]);
  vi.spyOn(pullsApi, "files").mockResolvedValue([
    { path: "auth/redirect.ts", previous_path: null, status: "modified", additions: 2, deletions: 1, patch: null, viewed: false, viewed_synced: false },
  ]);
  vi.spyOn(pullsApi, "details").mockResolvedValue({ details: [{ project_id: "p", number: 142, comment_count: 3 }], paused: [] } as never);
  vi.spyOn(pullsApi, "forges").mockResolvedValue([{ id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: true, enabled: true, accounts: ["me"], viewer: "me", problem: null }]);
  vi.spyOn(pullsApi, "projectRepos").mockResolvedValue([]);
  vi.spyOn(pullsApi, "stack").mockResolvedValue({ layers: [], position: 0 } as never);
  vi.spyOn(pullsApi, "reviewerCandidates").mockResolvedValue([]);
  vi.spyOn(pullsApi, "labelCandidates").mockResolvedValue([]);
  vi.spyOn(pullsApi, "update").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "mergeMethodSetting").mockResolvedValue(null);
  vi.spyOn(pullsApi, "timeline").mockResolvedValue([1, 2, 3].map((id) => ({ id: String(id), kind: "commented", actor: "sam", created_at: null, text: `Comment ${id}` })) as never);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const merge = () => screen.getByRole("button", { name: /^Merge$/ });

describe("one pull request as a page", () => {
  it.each([[0, "Approved"], [1, "1 approval"], [3, "3 approvals"], [undefined, "Approved"]] as const)("shows the known approval count %s (a known zero reads as unknown) in all three approved placements", async (count, words) => {
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, approval_count: count }], paused: [] });
    await show(detail({ review_state: "approved" }));
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent(words);
    expect(document.querySelector(".pulls-banner")).toHaveTextContent(`${words}. Checks passed and there are no conflicts.`);
    expect(document.querySelector(".pull-merge-hint")).toHaveTextContent(count ? `${words} · No conflicts` : "No conflicts");
    expect(merge()).toBeEnabled();
  });

  it.each([
    [{ draft: true }, "mergeable", "Not requested", false],
    [{ review_state: "changes_requested" }, "mergeable", "Changes requested", false],
    [{ review_state: "review_required" }, "mergeable", "Not requested", false],
    [{ review_state: "approved" }, "unknown", "2 approvals", true],
  ] as const)("keeps approval counts separate from precedence and merge eligibility %j", async (over, mergeable, words, enabled) => {
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, approval_count: 2 }], paused: [] });
    await show({ ...detail(over, mergeable), reviewers: [] });
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent(words);
    expect(merge().hasAttribute("disabled")).toBe(!enabled);
    expect(document.querySelector(".pull-merge-hint")?.textContent ?? "").not.toContain("approvals · No conflicts");
    expect(document.querySelector(".pulls-banner")?.textContent ?? "").not.toContain("approvals. Checks passed");
  });

  it("names the person's own requested changes on the merge row, and keeps Merge disabled", async () => {
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, viewer_review_state: "changes_requested" }], paused: [] });
    await show(detail({ review_state: "changes_requested" }));
    expect(document.querySelector(".pull-merge-hint")).toHaveTextContent("You requested changes. Merge needs an approval.");
    expect(merge()).toBeDisabled();
  });

  it("uses the current revision and forces a count read after approving", async () => {
    vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, requested_reviewers: [{ name: "me", kind: "user" }], approval_count: 0 }], paused: [] });
    await show(detail({ review_state: "review_required", updated_at: "t1" }));
    // The read waits for the loaded revision: no request ever carries a null one.
    expect(vi.mocked(pullsApi.details).mock.calls.map(([body]) => body.pulls[0]?.updated_at)).toEqual(["t1"]);
    expect(pullsApi.details).toHaveBeenLastCalledWith({ pulls: [{ project_id: "p", number: 142, updated_at: "t1" }], fresh: false }, expect.any(AbortSignal));
    vi.mocked(pullsApi.detail).mockResolvedValue(detail({ review_state: "approved", updated_at: "t1" }));
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, approval_count: 1 }], paused: [] });
    fireEvent.click(screen.getByRole("button", { name: "Approve" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(pullsApi.details).toHaveBeenLastCalledWith(expect.objectContaining({ fresh: true }), expect.any(AbortSignal));
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("1 approval");
  });

  it("keeps the unknown fallback while approval details are paused", async () => {
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [], paused: ["approval_count"] });
    await show(detail({ review_state: "approved" }));
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("Approved");
    expect(document.querySelector(".pulls-banner")).toHaveTextContent("Approved. Checks passed and there are no conflicts.");
    expect(document.querySelector(".pull-merge-hint")).toHaveTextContent("No conflicts");
    expect(merge()).toBeEnabled();
  });

  it("fences delayed details when the selected project and number change", async () => {
    let oldReply!: (value: Awaited<ReturnType<typeof pullsApi.details>>) => void;
    vi.mocked(pullsApi.detail).mockImplementation(async (projectId, number) => detail({ number, review_state: "approved", updated_at: projectId }));
    vi.mocked(pullsApi.details).mockImplementation(async (body) => body.pulls[0]?.project_id === "p"
      ? new Promise((resolve) => { oldReply = resolve; })
      : { details: [{ project_id: "q", number: 143, approval_count: 2 }], paused: [] });
    const view = render(<PullDetail layout="page" projectId="p" number={142} />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    view.rerender(<PullDetail layout="page" projectId="q" number={143} />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("2 approvals");
    await act(async () => oldReply({ details: [{ project_id: "p", number: 142, approval_count: 8 }], paused: [] }));
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("2 approvals");
    expect(pullsApi.details).toHaveBeenLastCalledWith({ pulls: [{ project_id: "q", number: 143, updated_at: "q" }], fresh: false }, expect.any(AbortSignal));
  });

  it("bypasses the details cache on a manual offline retry", async () => {
    useConnection.setState({ offline: true });
    await show(detail({ updated_at: "t1" }));
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(pullsApi.details).toHaveBeenLastCalledWith({ pulls: [{ project_id: "p", number: 142, updated_at: "t1" }], fresh: true }, expect.any(AbortSignal));
  });

  it("keeps a fresh approval after a delayed background reply and rereads changed revisions", async () => {
    const stop = startDataRefresh();
    try {
      vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
      vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, requested_reviewers: [{ name: "me", kind: "user" }], approval_count: 0 }], paused: [] });
      await show(detail({ review_state: "review_required", updated_at: "t1" }));
      let oldReply!: (value: Awaited<ReturnType<typeof pullsApi.details>>) => void;
      vi.mocked(pullsApi.details).mockImplementationOnce(() => new Promise((resolve) => { oldReply = resolve; }));
      act(() => dataChanged("pull:p:142"));
      await act(async () => void (await vi.advanceTimersByTimeAsync(COALESCE_MS)));
      vi.mocked(pullsApi.detail).mockResolvedValue(detail({ review_state: "approved", updated_at: "t1" }));
      vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, approval_count: 1 }], paused: [] });
      fireEvent.click(screen.getByRole("button", { name: "Approve" }));
      await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
      expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("1 approval");
      await act(async () => oldReply({ details: [{ project_id: "p", number: 142, approval_count: 0 }], paused: [] }));
      expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("1 approval");
      vi.mocked(pullsApi.detail).mockResolvedValue(detail({ review_state: "approved", updated_at: "t2" }));
      vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, approval_count: 2 }], paused: [] });
      act(() => dataChanged("pull:p:142"));
      await act(async () => void (await vi.advanceTimersByTimeAsync(COALESCE_MS)));
      expect(pullsApi.details).toHaveBeenLastCalledWith({ pulls: [{ project_id: "p", number: 142, updated_at: "t2" }], fresh: false }, expect.any(AbortSignal));
      expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("2 approvals");
    } finally {
      stop();
    }
  });

  it("pr-detail-failed: names the failing check in a banner, links its log, offers Fix in a thread, and blocks Merge", async () => {
    const refreshAll = vi.fn(() => Promise.resolve());
    useWorkspace.setState({ engines: { status: "ready", data: [{ id: "claude", name: "Claude Code", installed: true }], error: null }, refreshAll, threads: {} } as never);
    const createThread = vi.spyOn(api, "createThread").mockResolvedValue({ id: "t-fix", project_id: "p" } as never);
    const startRun = vi.spyOn(api, "startRun").mockResolvedValue({ id: "r-fix" } as never);
    window.location.hash = "";
    await show(detail({ checks_state: "fail", checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e (macOS)"] } }));
    const banner = screen.getByText("e2e (macOS) failed", { selector: "b" }).closest(".pulls-banner") as HTMLElement;
    expect(banner).toHaveTextContent("login ignores unsafe next values");
    expect(within(banner).getByRole("link", { name: "View log" })).toHaveAttribute("href", "https://example.com/log");
    const fixButton = within(banner).getByRole("button", { name: "Fix in a thread" });
    expect(fixButton).toBeInTheDocument();
    expect(merge()).toBeDisabled();
    expect(screen.getByText("Merge is blocked by a failing check.")).toBeInTheDocument();
    // The side card names the count, and each job says how it ended.
    expect(screen.getByText("Checks").nextElementSibling).toHaveTextContent("1 failed");
    expect(screen.getByText("Failed")).toBeInTheDocument();
    expect(screen.getByText("Passed", { selector: "b" })).toBeInTheDocument();
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("Requested from @sam");

    fireEvent.click(fixButton);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(createThread).toHaveBeenCalledWith(expect.objectContaining({ project_id: "p", engine: "claude", title: "Fix e2e (macOS) on #142" }));
    expect(startRun).not.toHaveBeenCalled();
    expect(useUi.getState().drafts["t-fix"]).toContain("Return to the page people came from");
    expect(useUi.getState().drafts["t-fix"]).toContain("login ignores unsafe next values");
    expect(useUi.getState().drafts["t-fix"]).toContain("https://example.com/log");
    expect(refreshAll).toHaveBeenCalled();
    expect(window.location.hash).toBe("#/threads/t-fix");
  });

  it("pr-detail-conflict: names a conflict in ink, saying only what the service says", async () => {
    await show(detail({ review_state: "approved" }, "conflicting"));
    const banner = screen.getByText("Conflicts with main", { selector: "b" }).closest(".pulls-banner") as HTMLElement;
    expect(banner).toHaveTextContent("Conflicts with main Merging is blocked.");
    expect(banner).not.toHaveAttribute("data-tone");
    expect(screen.getByText("Conflicts").nextElementSibling).toHaveTextContent("Yes");
    expect(screen.getByText("Conflicts").nextElementSibling).not.toHaveAttribute("data-tone");
    expect(merge()).toBeDisabled();
    expect(screen.getByText("Resolve the conflict to merge.")).toBeInTheDocument();
  });

  it("pr-detail-changes: is amber for changes requested on the person's own pull request, and ink on someone else's", async () => {
    await show(detail({ review_state: "changes_requested", author: "me" }));
    const mine = document.querySelector(".pulls-banner") as HTMLElement;
    expect(mine).toHaveTextContent("Changes requested");
    expect(mine).toHaveAttribute("data-tone", "warn");
    expect(screen.getByText("Review").nextElementSibling).toHaveAttribute("data-tone", "warn");
    cleanup();
    await show(detail({ review_state: "changes_requested", author: "riley" }));
    expect(document.querySelector(".pulls-banner")).toHaveTextContent("Changes requested");
    expect(document.querySelector(".pulls-banner")).not.toHaveAttribute("data-tone");
    expect(screen.getByText("Review").nextElementSibling).not.toHaveAttribute("data-tone");
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("Changes requested");
    expect(screen.getByText("Merge needs an approval.")).toBeInTheDocument();
    expect(merge()).toBeDisabled();
  });

  it("says Checks are still running under a Merge that waits for them", async () => {
    await show(detail({ checks_state: "pending", checks: { total: 4, passing: 2, failing: 0, running: 2, failing_names: [] } }));
    expect(screen.getByText("Checks are still running.")).toBeInTheDocument();
    expect(merge()).toBeDisabled();
  });

  it("pr-detail-draft: offers Ready for review on a draft, which marks it ready", async () => {
    await show(detail({ draft: true }));
    expect(screen.getByText("Draft. Nobody is asked to review it yet.")).toBeInTheDocument();
    expect(screen.getByText("Status").nextElementSibling).toHaveTextContent("Draft");
    expect(screen.getByText("Review").nextElementSibling).toHaveTextContent("Not requested");
    expect(screen.getByText("Mark it ready for review to merge.")).toBeInTheDocument();
    expect(merge()).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Ready for review" }));
    expect(pullsApi.update).toHaveBeenCalledWith("p", 142, { draft: false });
  });

  it("titles the Summary card only when the description does not open with that heading", async () => {
    await show({ ...detail(), body: "## Summary\n\n- one" });
    expect(document.querySelector(".pull-summary > b")).toBeNull();
    cleanup();
    await show({ ...detail(), body: "Fixes the redirect." });
    expect(document.querySelector(".pull-summary > b")).toHaveTextContent("Summary");
  });

  it("pr-detail-loading: shapes the loading page like the frame: a title bar, two cards of lines and a side card, drawn after the wait", async () => {
    let finish: (value: PullRequestDetail) => void = () => {};
    await show(new Promise<PullRequestDetail>((resolve) => { finish = resolve; }));
    expect(document.querySelector(".pull-skel-card")).toBeNull();
    await act(async () => void (await vi.advanceTimersByTimeAsync(600)));
    const cards = [...document.querySelectorAll(".pull-skel-card")].map((card) => [...card.querySelectorAll("i")].map((line) => (line as HTMLElement).style.width));
    expect(cards).toEqual([["40%", "100%", "82%"], ["30%", "90%", "64%"], ["100%", "100%", "100%", "100%"]]);
    finish(detail());
  });

  it("keeps the page bar mounted from loading through an error and a retry to the loaded page", async () => {
    let finish: (value: PullRequestDetail) => void = () => {};
    vi.mocked(pullsApi.detail)
      .mockRejectedValueOnce(new ApiFailure("unreachable", "bad gateway", 502))
      .mockImplementationOnce(() => new Promise<PullRequestDetail>((resolve) => { finish = resolve; }));
    render(<PullDetail layout="page" projectId="p" number={142} />);
    const bar = document.querySelector(".page-bar") as HTMLElement;
    expect([...document.querySelectorAll(".pull-page-tabs button")].map((tab) => tab.textContent)).toEqual(["Summary", "Guide", "Conversation", "Files changed", "Checks"]);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(document.querySelector(".page-bar")).toBe(bar);
    bar.tabIndex = -1;
    bar.focus();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(document.querySelector(".page-bar")).toBe(bar);
    finish(detail());
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByRole("button", { name: /^Merge$/ })).toBeInTheDocument();
    expect(document.querySelector(".page-bar")).toBe(bar);
    expect(document.activeElement).toBe(bar);
  });

  it("shows the base branch as plain text in the Status card, with no input inside it", async () => {
    await show(detail());
    const card = document.querySelector(".pull-status") as HTMLElement;
    expect(card).toHaveTextContent("main");
    expect(card.querySelector("input, select")).toBeNull();
  });

  it("offers no base-branch change while the service reports no permission for it", async () => {
    await show(detail());
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    expect(screen.queryByRole("menuitem", { name: "Change base branch" })).toBeNull();
    expect(document.querySelector(".pull-status input")).toBeNull();
    expect(document.querySelector("input[aria-label='Base branch']")).toBeNull();
  });

  it("renders the base branch field only after Change base branch is chosen, when the service allows it", async () => {
    await show({ ...detail(), can_change_base: true } as never);
    const card = document.querySelector(".pull-status") as HTMLElement;
    expect(card.querySelector("input")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Change base branch" }));
    expect(card.querySelector("input[aria-label='Base branch']")).toHaveValue("main");
  });

  it("reads the activity only when the Conversation tab opens, and keeps its own count after", async () => {
    // Five events against a comment_count of three, so the two sources cannot be mistaken for each other.
    vi.mocked(pullsApi.timeline).mockResolvedValue(
      [1, 2, 3, 4, 5].map((id) => ({ id: String(id), kind: "commented", actor: "sam", created_at: null, text: `Item ${id}` })) as never,
    );
    await show(detail());
    expect(pullsApi.timeline).not.toHaveBeenCalled();
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toContain("Conversation · 3");
    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(pullsApi.timeline).toHaveBeenCalledTimes(1);
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toContain("Conversation · 5");
    fireEvent.click(screen.getByRole("tab", { name: /^Summary/ }));
    // Back on another tab the count stays the activity's, not the comments'.
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toContain("Conversation · 5");
    expect(pullsApi.timeline).toHaveBeenCalledTimes(1);
  });

  it("counts the Conversation tab from everything it lists, commits included", async () => {
    vi.mocked(pullsApi.timeline).mockResolvedValue([
      { id: "a1", kind: "committed", actor: "Ada", created_at: "2026-11-05T01:05:00Z", text: "Fix the redirect" },
      { id: "b2", kind: "committed", actor: "Ada", created_at: "2026-11-05T01:06:00Z", text: "Add a test" },
      { id: "7", kind: "commented", actor: "sam", created_at: "2026-11-05T02:00:00Z", text: "Looks good" },
      { id: "8", kind: "reviewed", actor: "sam", created_at: "2026-11-05T03:00:00Z", text: "approved" },
    ] as never);
    await show({ ...detail(), pull: { ...detail().pull } });
    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    const tabs = screen.getAllByRole("tab").map((tab) => tab.textContent);
    expect(tabs).toContain("Conversation · 4");
  });

  it("counts files, checks and comments in the tab names", async () => {
    await show(detail());
    const tabs = screen.getAllByRole("tab").map((tab) => tab.textContent);
    expect(tabs).toEqual(["Summary", "Guide", "Conversation · 3", "Files changed · 2", "Checks · 4"]);
  });

  it("shows the change breakdown and the linked threads on the Summary, and asks for both once", async () => {
    vi.mocked(pullsApi.linkedThreads).mockResolvedValue([{ id: "t9", project_id: "p", title: "Fix login redirect", engine: "claude", worktree: null, active_run: null, last_run_state: "completed", updated_at: new Date().toISOString() } as never]);
    await show(detail());
    expect(screen.getByText("Change breakdown")).toBeInTheDocument();
    expect(screen.getByText("Linked threads · 1")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /Fix login redirect/ })).toBeInTheDocument();
    expect(pullsApi.breakdown).toHaveBeenCalledWith("p", 142, expect.anything());
    expect(pullsApi.linkedThreads).toHaveBeenCalledTimes(1);
  });

  it("pr-detail-merge-menu: chooses the merge method and options from the Merge method menu", async () => {
    await show(detail({ review_state: "approved" }));
    fireEvent.click(screen.getByRole("button", { name: /Squash and merge/ }));
    const menu = screen.getByRole("menu", { name: "Merge method" });
    expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Squash and merge", "Create a merge commit", "Rebase and merge"]);
    expect(within(menu).getAllByRole("menuitemcheckbox").map((item) => item.textContent)).toEqual(["Merge when checks pass", "Delete branch after merge"]);
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Rebase and merge" }));
    expect(screen.getByRole("button", { name: /Rebase and merge/ })).toBeInTheDocument();
  });

  it("starts the merge menu and its dialog on the project's merge method", async () => {
    vi.mocked(pullsApi.mergeMethodSetting).mockResolvedValue("rebase");
    await show(detail({ review_state: "approved" }));
    expect(pullsApi.mergeMethodSetting).toHaveBeenCalledWith("p", expect.anything());
    expect(screen.getByRole("button", { name: /Rebase and merge/ })).toBeInTheDocument();
    fireEvent.click(merge());
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    // The page's menu chose the method, so the dialog only says which.
    expect(screen.getByText("Rebase and merge #142 into main.")).toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Merge method" })).toBeNull();
  });

  it("waits for the project's merge method before the page dialog opens", async () => {
    let release: (value: string | null) => void = () => undefined;
    const setting = new Promise<string | null>((resolve) => { release = resolve; });
    vi.mocked(pullsApi.mergeMethodSetting).mockReturnValue(setting);
    await show(detail({ review_state: "approved" }));
    // The setting is still loading, so Merge waits for it instead of opening on the fallback.
    fireEvent.click(merge());
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.queryByText("Merge pull request")).toBeNull();
    await act(async () => { release("rebase"); await Promise.resolve(); });
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByText("Rebase and merge #142 into main.")).toBeInTheDocument();
  });

  it("shares Merge when checks pass and Delete branch after merge between the menu and the dialog", async () => {
    vi.spyOn(pullsApi, "creditsSetting").mockResolvedValue(false);
    resetMergeOptions();
    await show(detail({ review_state: "approved" }));
    fireEvent.click(screen.getByRole("button", { name: /Squash and merge/ }));
    // The two options are checkboxes with a plain check when on, and choosing one closes the menu.
    fireEvent.click(within(screen.getByRole("menu", { name: "Merge method" })).getByRole("menuitemcheckbox", { name: "Merge when checks pass" }));
    expect(screen.queryByRole("menu", { name: "Merge method" })).toBeNull();
    fireEvent.click(merge());
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByRole("checkbox", { name: "Merge when checks pass" })).toBeChecked();
    // Ticking in the dialog shows ticked in the menu.
    fireEvent.click(screen.getByRole("checkbox", { name: "Delete the branch" }));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.click(screen.getByRole("button", { name: /Squash and merge/ }));
    const menu = screen.getByRole("menu", { name: "Merge method" });
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Merge when checks pass" })).toHaveAttribute("aria-checked", "true");
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Delete branch after merge" })).toHaveAttribute("aria-checked", "true");
    expect(menu.querySelectorAll(".menu-check")).toHaveLength(2);
  });

  it("pr-detail-offline: says it is offline, with Retry, and Merge waits for a connection", async () => {
    useConnection.setState({ offline: true });
    await show(detail());
    expect(screen.getByText(/You’re offline\. Showing what was loaded/)).toBeInTheDocument();
    expect(screen.getByText("Merge needs a connection.")).toBeInTheDocument();
    expect(merge()).toBeDisabled();
  });

  it("pr-detail-error-uncached: says the details did not load when nothing is cached, and Try again asks again", async () => {
    vi.mocked(pullsApi.detail).mockRejectedValue(new ApiFailure("bad_gateway", "no", 502));
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByRole("heading", { name: "Pull request #142" })).toBeInTheDocument();
    expect(screen.getByText("Couldn’t load details.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(pullsApi.detail).toHaveBeenCalledTimes(2);
  });

  it("shows nothing for 400 ms while it loads, then quiet cards", async () => {
    vi.mocked(pullsApi.detail).mockReturnValue(new Promise(() => {}));
    render(<PullDetail layout="page" projectId="p" number={142} />);
    expect(document.querySelectorAll(".pull-skel-card")).toHaveLength(0);
    act(() => void vi.advanceTimersByTime(400));
    expect(document.querySelectorAll(".pull-skel-card").length).toBeGreaterThan(0);
  });

  it("filters the changed files, and says what the pull request does change when none match", async () => {
    vi.spyOn(pullsApi, "revisions").mockResolvedValue([]);
    await show({ ...detail(), changed_files: 1 });
    fireEvent.click(screen.getByRole("tab", { name: /^Files changed/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByRole("status", { name: "" })).toHaveTextContent("0 of 1 files viewed");
    fireEvent.change(screen.getByRole("textbox", { name: "Filter files" }), { target: { value: "migrations" } });
    expect(screen.getByText("No files match \u201cmigrations\u201d")).toBeInTheDocument();
    expect(screen.getByText("This pull request changes auth/redirect.ts.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Clear filter" }));
    expect(screen.queryByText(/No files match/)).toBeNull();
  });

  it("shows GitHub's own viewed state for the files and marks a file", async () => {
    vi.mocked(pullsApi.files).mockResolvedValue([
      { path: "auth/login.ts", previous_path: null, status: "modified", additions: 1, deletions: 0, patch: null, viewed: true, viewed_synced: true },
      { path: "auth/redirect.ts", previous_path: null, status: "modified", additions: 2, deletions: 1, patch: null, viewed: false, viewed_synced: false },
    ]);
    const setViewed = vi.spyOn(pullsApi, "setViewed").mockResolvedValue(undefined);
    await show(detail());
    fireEvent.click(screen.getByRole("tab", { name: /^Files changed/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getByRole("status", { name: "" })).toHaveTextContent("1 of 2 files viewed");
    expect(screen.getByRole("checkbox", { name: "Viewed auth/login.ts" })).toBeChecked();
    fireEvent.click(screen.getByRole("checkbox", { name: "Viewed auth/redirect.ts" }));
    expect(setViewed).toHaveBeenCalledWith("p", 142, ["auth/redirect.ts"], true);
  });

  it("keeps a mark GitHub did not save, says so, and re-reads the files", async () => {
    const unmarked = { path: "auth/redirect.ts", previous_path: null, status: "modified", additions: 2, deletions: 1, patch: null, viewed: false, viewed_synced: false };
    const kept = { ...unmarked, viewed: true, viewed_synced: false };
    vi.mocked(pullsApi.files).mockResolvedValueOnce([unmarked]).mockResolvedValue([kept]);
    vi.spyOn(pullsApi, "setViewed").mockRejectedValue(
      new ApiFailure("viewed_unsynced", "GitHub did not save the viewed mark for auth/redirect.ts. It is kept in Orbyn. HTTP 403: Resource not accessible by integration", 502),
    );
    useUi.setState({ toasts: [] });
    await show({ ...detail(), changed_files: 1 });
    fireEvent.click(screen.getByRole("tab", { name: /^Files changed/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    fireEvent.click(screen.getByRole("checkbox", { name: "Viewed auth/redirect.ts" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual([
      "Couldn't mark that. GitHub did not save the viewed mark for auth/redirect.ts. It is kept in Orbyn. HTTP 403: Resource not accessible by integration",
    ]);
    expect(pullsApi.files).toHaveBeenCalledTimes(2);
    expect(screen.getByRole("checkbox", { name: "Viewed auth/redirect.ts" })).toBeChecked();
    expect(screen.getByRole("status", { name: "" })).toHaveTextContent("1 of 1 files viewed");
  });

  it("says how many checks failed above the Checks tab, in place of the state banner", async () => {
    await show(detail({ checks_state: "fail", checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e (macOS)"] } }));
    fireEvent.click(screen.getByRole("tab", { name: /^Checks/ }));
    expect(screen.getByText("1 check failed")).toBeInTheDocument();
    expect(screen.queryByText("e2e (macOS) failed", { selector: "b" })).toBeNull();
  });

  it("asks before closing, and closes only on the confirmation", async () => {
    vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);
    await show(detail());
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Close pull request" }));
    expect(pullsApi.action).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole("dialog", { hidden: true })).getByRole("button", { name: "Close pull request" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "close");
  });

  it("reads the review request again after Approve, so the banner goes", async () => {
    vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, requested_reviewers: [{ name: "me", kind: "user" }], comment_count: 3 }], paused: [] } as never);
    await show(detail({ review_state: "review_required" }));
    expect(screen.getByText("Your review is requested")).toBeInTheDocument();
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, requested_reviewers: [], comment_count: 3 }], paused: [] } as never);
    fireEvent.click(screen.getByRole("button", { name: "Approve" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.queryByText("Your review is requested")).toBeNull();
  });

});

describe("Request changes", () => {
  const asked = () =>
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 142, requested_reviewers: [{ name: "me", kind: "user" }], comment_count: 3 }], paused: [] } as never);
  const open = async (over: Record<string, unknown> = {}) => {
    asked();
    await show(detail({ review_state: "review_required", ...over }));
    fireEvent.click(screen.getByRole("button", { name: "Request changes" }));
  };
  const note = () => screen.getByRole("textbox", { name: "What needs to change?" });
  const card = () => within(screen.getByRole("region", { name: "Request changes" }));
  const send = () => card().getByRole("button", { name: /^(Request changes|Try again)$/ });
  const flushAll = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));

  it.each([
    ["another project", "q", "first", 142],
    ["another repository", "p", "second", 142],
    ["another pull", "p", "first", 143],
  ] as const)("clears an unsent note when the same view shows %s, even at the same SHA", async (_, projectId, repoId, number) => {
    vi.mocked(pullsApi.detail).mockImplementation(async (_project, selected) => detail({ number: selected, review_state: "review_required" }));
    vi.mocked(pullsApi.details).mockImplementation(async ({ pulls }) => ({
      details: [{ ...pulls[0], requested_reviewers: [{ name: "me", kind: "user" }], comment_count: 3 }], paused: [],
    } as never));
    const page = (project: string, repo: string, selected: number) => (
      <PullRepoScope repoId={repo}><PullDetail layout="page" projectId={project} number={selected} /></PullRepoScope>
    );
    const view = render(page("p", "first", 142));
    await flushAll();
    await flushAll();
    fireEvent.click(screen.getByRole("button", { name: "Request changes" }));
    fireEvent.change(note(), { target: { value: "Keep this private" } });
    view.rerender(page(projectId, repoId, number));
    expect(screen.queryByDisplayValue("Keep this private")).toBeNull();
    await flushAll();
    await flushAll();
    fireEvent.click(screen.getByRole("button", { name: "Request changes" }));
    expect(note()).toHaveValue("");
  });

  it("pr-review-open, pr-review-filled: opens a card under the merge row, and sends only once there is a note", async () => {
    vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
    await open();
    expect(screen.getByText("Your note is sent to the author.")).toBeInTheDocument();
    expect(send()).toBeDisabled();
    fireEvent.change(note(), { target: { value: "Reject //evil.com" } });
    expect(send()).toBeEnabled();
    fireEvent.click(send());
    await flushAll();
    expect(pullsApi.review).toHaveBeenCalledWith("p", 142, "request_changes", "Reject //evil.com", [], undefined, "abc");
  });

  it("keeps a stale review and requires confirmation of the new commit before a manual resend", async () => {
    const review = vi.spyOn(pullsApi, "review").mockRejectedValueOnce(new ApiFailure("pull_head_changed", "changed", 409)).mockResolvedValue(undefined);
    await open();
    fireEvent.change(note(), { target: { value: "Keep this note" } });
    vi.mocked(pullsApi.detail).mockResolvedValue({ ...detail({ review_state: "review_required" }), head_sha: "def" });
    fireEvent.click(send());
    await flushAll();
    expect(note()).toHaveValue("Keep this note");
    expect(send()).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "I reviewed def" }));
    expect(review).toHaveBeenCalledTimes(1);
    fireEvent.click(send());
    await flushAll();
    expect(review).toHaveBeenLastCalledWith("p", 142, "request_changes", "Keep this note", [], undefined, "def");
  });

  it("pr-review-busy: shows a spinner and Requesting… while it waits, with the note and Cancel locked", async () => {
    vi.spyOn(pullsApi, "review").mockReturnValue(new Promise(() => {}));
    await open();
    fireEvent.change(note(), { target: { value: "x" } });
    fireEvent.click(send());
    await flushAll();
    expect(screen.getByRole("button", { name: "Requesting…" })).toBeDisabled();
    expect(note()).toBeDisabled();
    expect(card().getByRole("button", { name: "Cancel" })).toBeDisabled();
  });

  it("pr-review-done: becomes a timeline entry, labels the title, and says so on the merge row", async () => {
    vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
    await open();
    fireEvent.change(note(), { target: { value: "Fix this" } });
    fireEvent.click(send());
    await flushAll();
    expect(screen.getByRole("region", { name: "You requested changes" })).toBeInTheDocument();
    expect(screen.getByText("Fix this")).toBeInTheDocument();
    expect(screen.getByText("Changes requested", { selector: ".pull-changes-label" })).toBeInTheDocument();
    expect(screen.getByText("You requested changes. Merge needs an approval.")).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "What needs to change?" })).toBeNull();
  });

  it("pr-review-error: keeps the note and says nothing was sent when the forge refuses", async () => {
    vi.spyOn(pullsApi, "review").mockRejectedValue(new ApiFailure("git_failed", "boom", 409));
    await open();
    fireEvent.change(note(), { target: { value: "Keep me" } });
    fireEvent.click(send());
    await flushAll();
    expect(screen.getByText("Couldn’t submit the review. Nothing was sent.")).toBeInTheDocument();
    expect(note()).toHaveValue("Keep me");
    expect(screen.getByRole("button", { name: "Try again" })).toBeEnabled();
  });

  it("names the forge when it cannot take a review", async () => {
    vi.spyOn(pullsApi, "review").mockRejectedValue(new ApiFailure("unsupported", "no", 422));
    await open();
    fireEvent.change(note(), { target: { value: "x" } });
    fireEvent.click(send());
    await flushAll();
    expect(screen.getByText("GitHub doesn’t provide that here.")).toBeInTheDocument();
  });

  it("pr-review-own: will not request changes on your own pull request, and Approve is off too", async () => {
    asked();
    await show(detail({ review_state: "review_required", author: "me" }));
    expect(screen.getByText("You opened this pull request.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Approve" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Request changes" }));
    expect(screen.getByText("You can’t review your own pull request.")).toBeInTheDocument();
    expect(send()).toBeDisabled();
  });

  it("asks before throwing away a note on Escape, and closes at once with none", async () => {
    await open();
    fireEvent.keyDown(note(), { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "What needs to change?" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Request changes" }));
    fireEvent.change(note(), { target: { value: "draft" } });
    fireEvent.keyDown(note(), { key: "Escape" });
    expect(note()).toBeInTheDocument();
    fireEvent.click(within(screen.getByRole("dialog", { hidden: true })).getByRole("button", { name: "Discard" }));
    await flushAll();
    expect(screen.queryByRole("textbox", { name: "What needs to change?" })).toBeNull();
  });

  it("keeps the Request changes button in the banner, pressed, while the card is open", async () => {
    await open();
    expect(screen.getAllByRole("button", { name: "Request changes" })).toHaveLength(2);
    expect(screen.getAllByRole("button", { name: "Request changes" })[0]).toHaveAttribute("aria-pressed", "true");
  });

  it("closes from any control of the card on Escape, and asks first when there is a note", async () => {
    await open();
    fireEvent.keyDown(card().getByRole("button", { name: "Cancel" }), { key: "Escape" });
    expect(screen.queryByRole("region", { name: "Request changes" })).toBeNull();
  });

  it("keeps the note when the card is closed and opened again", async () => {
    await open();
    fireEvent.change(note(), { target: { value: "Remember me" } });
    fireEvent.click(card().getByRole("button", { name: "Cancel" }));
    fireEvent.click(within(screen.getByRole("dialog", { hidden: true })).getByRole("button", { name: "Discard" }));
    await flushAll();
    fireEvent.click(screen.getByRole("button", { name: "Request changes" }));
    expect(note()).toHaveValue("Remember me");
  });

  it("dims the merge row while the card is open, and expands the checks again once it is sent", async () => {
    vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
    await open();
    expect(document.querySelector(".pull-merge")).toHaveAttribute("data-dim");
    expect(screen.queryByText("lint")).toBeNull();
    fireEvent.change(note(), { target: { value: "x" } });
    fireEvent.click(send());
    await flushAll();
    expect(document.querySelector(".pull-merge")).not.toHaveAttribute("data-dim");
    expect(screen.getByText("lint")).toBeInTheDocument();
  });

  it("puts the sent note in the left column as an entry, and the label as a neutral pill", async () => {
    vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
    await open();
    fireEvent.change(note(), { target: { value: "Fix this" } });
    fireEvent.click(send());
    await flushAll();
    const entry = screen.getByRole("region", { name: "You requested changes" });
    expect(entry.closest(".pull-main")).not.toBeNull();
    expect(entry).toHaveTextContent("You requested changes · just now");
    expect(screen.getByText("Changes requested", { selector: ".pull-changes-label" })).toBeInTheDocument();
  });

  it("says Changes requested by you in the Review row, and counts the review in the Conversation tab", async () => {
    vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
    asked();
    await show({ ...detail({ review_state: "review_required" }), reviewers: ["me"] });
    fireEvent.click(screen.getByRole("button", { name: "Request changes" }));
    expect(screen.getByText("Requested from you")).toBeInTheDocument();
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toContain("Conversation · 3");
    // Once the review is in, the conversation lists it as a fourth entry.
    vi.mocked(pullsApi.timeline).mockResolvedValue([1, 2, 3, 4].map((id) => ({ id: String(id), kind: "commented", actor: "sam", created_at: null, text: `Item ${id}` })) as never);
    fireEvent.change(note(), { target: { value: "Fix this" } });
    fireEvent.click(send());
    await flushAll();
    expect(screen.getByText("Changes requested by you")).toBeInTheDocument();
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toContain("Conversation · 4");
    expect(document.querySelector(".pull-status b[data-tone=warn]")).toBeNull();
  });

  it("says the review may have been sent when the forge did not answer, and reads the reviews again", async () => {
    vi.spyOn(pullsApi, "review").mockRejectedValue(new ApiFailure("bad_gateway", "no", 504));
    await open();
    const reads = vi.mocked(pullsApi.detail).mock.calls.length;
    fireEvent.change(note(), { target: { value: "x" } });
    fireEvent.click(send());
    await flushAll();
    expect(screen.getByText(/It may have been sent/)).toBeInTheDocument();
    expect(vi.mocked(pullsApi.detail).mock.calls.length).toBeGreaterThan(reads);
  });
});

describe("the Run tab", () => {
  afterEach(() => {
    setRunLinkClient(null);
    useConnection.setState({ crewPreview: false });
    vi.unstubAllGlobals();
  });

  it("is absent while Crew Preview is off, so no Crew route is asked", async () => {
    await show(detail());
    expect(screen.queryByRole("tab", { name: "Run" })).toBeNull();
  });

  it("runpage: is drawn from the service's own run link when Crew Preview is on", async () => {
    const fetch = vi.fn(() => Promise.resolve(new Response(JSON.stringify({ task: "task-redirect" }), { status: 200 })));
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    await show(detail());
    expect(fetch).toHaveBeenCalledWith("/api/crew/flow/run-link?project=p&number=142", expect.anything());
    expect(screen.getByRole("tab", { name: "Run" })).toBeInTheDocument();
  });

  it("is drawn when Crew Preview turns on while the page is open", async () => {
    const fetch = vi.fn(() => Promise.resolve(new Response(JSON.stringify({ task: "task-redirect" }), { status: 200 })));
    vi.stubGlobal("fetch", fetch);
    await show(detail());
    expect(screen.queryByRole("tab", { name: "Run" })).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    act(() => useConnection.setState({ crewPreview: true }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(fetch).toHaveBeenCalledWith("/api/crew/flow/run-link?project=p&number=142", expect.anything());
    expect(screen.getByRole("tab", { name: "Run" })).toBeInTheDocument();
  });

  it("runpage-none: is absent when the service says no Crew task made the pull request", async () => {
    const fetch = vi.fn(() => Promise.resolve(new Response(JSON.stringify({ code: "not_found", message: "no task made it" }), { status: 404 })));
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    await show(detail());
    expect(screen.queryByRole("tab", { name: "Run" })).toBeNull();
  });

  it("is drawn only when the client says a Crew task made the pull request", async () => {
    const forPull = vi.fn().mockResolvedValue({ task: "task-redirect" });
    setRunLinkClient({ forPull });
    await show(detail());
    expect(forPull).toHaveBeenCalledWith("p", 142, expect.anything());
    expect(screen.getByRole("tab", { name: "Run" })).toBeInTheDocument();
  });

  it("marks the header between the title and the sub line when a crew run made the pull request", async () => {
    const fetch = vi.fn(() => Promise.resolve(new Response(JSON.stringify({ task: "task-redirect" }), { status: 200 })));
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    await show(detail());
    const mark = screen.getByRole("button", { name: /^Crew run/ });
    // The frame's own tooltip: the marker says what pressing it does, and it is a control that does it.
    expect(mark).toHaveAttribute("title", "Made by a crew. Opens its run page.");
    expect(document.querySelector(".page-bar")).toContainElement(mark);
    expect(mark.previousElementSibling?.tagName).toBe("H1");
    expect(mark.nextElementSibling).toHaveClass("pull-sub");
  });

  it("opens the run page when the header's marker is pressed", async () => {
    vi.stubGlobal("fetch", runLinkRead());
    useConnection.setState({ crewPreview: true });
    await show(detail());
    expect(screen.getByRole("tab", { name: "Run" })).toHaveAttribute("aria-selected", "false");
    fireEvent.click(screen.getByRole("button", { name: /^Crew run/ }));
    const run = screen.getByRole("tab", { name: "Run" });
    expect(run).toHaveAttribute("aria-selected", "true");
    // The panel is the Run tab's own, so the run page is what the page shows now.
    expect(document.querySelector(".pull-page-body")).toHaveAttribute("aria-labelledby", run.id);
  });

  it("opens on the run page when the way in asked for it", async () => {
    vi.stubGlobal("fetch", runLinkRead());
    useConnection.setState({ crewPreview: true });
    await showOnRun();
    expect(screen.getByRole("tab", { name: "Run" })).toHaveAttribute("aria-selected", "true");
  });

  it("leaves the requested Run tab for the Summary when the run link read fails, as the doc says", async () => {
    const fetch = vi.fn((input: unknown) =>
      Promise.resolve(
        String(input).includes("/api/crew/flow/run-link")
          ? new Response(JSON.stringify({ code: "unavailable", message: "The service is not answering." }), { status: 503 })
          : new Response(JSON.stringify({ code: "not_found", message: "no run read here" }), { status: 404 }),
      ),
    );
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    await showOnRun();
    // A failed read names no run: the tab is left out, no empty page is drawn, and the Summary is what the page shows.
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.queryByRole("tab", { name: "Run" })).toBeNull();
    expect(screen.getByRole("tab", { name: /^Summary/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByText("Opening the run page")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps the requested Run tab drawn and selected while its lookup is pending", async () => {
    // A run link read that never answers: the tab the way in asked for stays drawn, selected and tabbable meanwhile.
    vi.stubGlobal("fetch", vi.fn(() => new Promise<Response>(() => {})));
    useConnection.setState({ crewPreview: true });
    await showOnRun();
    const run = screen.getByRole("tab", { name: "Run" });
    expect(run).toHaveAttribute("aria-selected", "true");
    expect(run).toHaveAttribute("tabindex", "0");
    expect(screen.getByText("Opening the run page")).toBeInTheDocument();
  });

  it("leaves the run page for the Summary when no run link names a run", async () => {
    const fetch = vi.fn(() => Promise.resolve(new Response(JSON.stringify({ code: "not_found", message: "no task made it" }), { status: 404 })));
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    await showOnRun();
    expect(screen.queryByRole("tab", { name: "Run" })).toBeNull();
    expect(screen.getByRole("tab", { name: /^Summary/ })).toHaveAttribute("aria-selected", "true");
  });

  it("draws no header mark when no crew task made the pull request", async () => {
    const fetch = vi.fn(() => Promise.resolve(new Response(JSON.stringify({ code: "not_found", message: "no task made it" }), { status: 404 })));
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    await show(detail());
    expect(screen.queryByText("Crew run")).toBeNull();
  });

  it("proof-pr: renders Proof from Crew on Summary when Crew Preview is on and opens Run tab via Open the full report", async () => {
    const fetch = vi.fn((input: unknown) => {
      const url = String(input);
      if (url.includes("/api/crew/flow/run-link")) {
        return Promise.resolve(new Response(JSON.stringify({ task: "task-redirect" }), { status: 200 }));
      }
      if (url.endsWith("/api/crew/flow/tasks/task-redirect/run")) {
        return Promise.resolve(new Response(JSON.stringify({
          task: "task-redirect",
          crew: "crew-redirect",
          state: "passed",
          finished: true,
          checks: [{ label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 1000, proves: "Style.", commit: "abc1234" }],
          not_verified: ["Mobile callers."],
          commit: "abc1234",
          pull: { number: 142, branch: "fix/login", commit: "abc1234", head: "abc1234" },
          truncated: false,
        }), { status: 200 }));
      }
      if (url.endsWith("/api/crew/flow/tasks/task-redirect")) {
        return Promise.resolve(new Response(JSON.stringify({
          crew: "crew-redirect",
          row: {
            id: "task-redirect", name: "Fix redirect", kind: "implement", engine: "claude", owner: "Lead",
            state: "passed", could_not_start: false, resumed: false, round: 1,
            cells: [{ stage: "checks", state: "done", passed: 1, of: 1 }],
            created_at: "2026-11-07T12:00:00Z", updated_at: "2026-11-07T12:10:00Z",
          },
          brief: { purpose: "Fix redirect", files: [], budget_turns: 10, budget_minutes: 10 },
          lanes: [{ lane: "Correctness", group: "code", task: "l1", round: 1, state: "passed", engine: "codex", findings: 0, confirmed: 0, unconfirmed: 0 }],
          findings: [],
          gates: [],
          rounds: [{ n: 1, task: "task-redirect", state: "passed" }],
          truncated: false,
        }), { status: 200 }));
      }
      return Promise.resolve(new Response(JSON.stringify({ code: "not_found", message: "missing" }), { status: 404 }));
    });
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    await show(detail({ head_sha: "abc1234" }));

    expect(screen.getByRole("heading", { name: "Proof from Crew" })).toBeInTheDocument();
    expect(screen.getByText("1 of 1 passed on abc1234")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Open the full report" }));
    expect(screen.getByRole("tab", { name: "Run" })).toHaveAttribute("aria-selected", "true");
  });

  it("proof-none: renders nothing when Crew Preview is off, and renders No proof from Crew on Summary when run-link returns 404", async () => {
    const fetch = vi.fn(() => Promise.resolve(new Response(JSON.stringify({ code: "not_found", message: "no task made it" }), { status: 404 })));
    vi.stubGlobal("fetch", fetch);
    await show(detail());
    expect(screen.queryByRole("heading", { name: "Proof from Crew" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "No proof from Crew" })).toBeNull();
    expect(fetch).not.toHaveBeenCalled();

    cleanup();
    useConnection.setState({ crewPreview: true });
    await show(detail());
    expect(screen.getByRole("heading", { name: "No proof from Crew" })).toBeInTheDocument();
    expect(
      screen.getByText("This pull request wasn't made by a crew, so there is nothing to verify here. You can still run Crew's checks on it."),
    ).toBeInTheDocument();
  });
});

describe("one pull request of the project's second repository", () => {
  const open = async () => {
    vi.mocked(pullsApi.detail).mockImplementation(() => Promise.resolve(detail()));
    render(
      <PullRepoScope repoId="r2">
        <PullDetail layout="page" projectId="p" number={142} />
      </PullRepoScope>,
    );
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  };

  it("reads its detail, files, checks, breakdown and linked threads from that repository", async () => {
    await open();
    expect(vi.mocked(pullsApi.detail).mock.calls[0]?.[5]).toBe("r2");
    expect(vi.mocked(pullsApi.files).mock.calls[0]?.[3]).toBe("r2");
    expect(vi.mocked(pullsApi.checks).mock.calls[0]?.[3]).toBe("r2");
    expect(vi.mocked(pullsApi.breakdown).mock.calls[0]?.[3]).toBe("r2");
    expect(vi.mocked(pullsApi.linkedThreads).mock.calls[0]?.[3]).toBe("r2");
  });

  it("asks the batched details for that repository, not the project's own", async () => {
    await open();
    const [body] = vi.mocked(pullsApi.details).mock.calls[0]!;
    expect(body.pulls).toEqual([expect.objectContaining({ project_id: "p", repo_id: "r2", number: 142 })]);
  });

  it("pull-detail-repo: names the repository under the title, first in the status card, and in the merge/review note", async () => {
    vi.spyOn(pullsApi, "projectRepos").mockResolvedValue([
      { id: "p", name: "orbyn-engineering", path: "/w/p", primary: true, trusted: true, is_git: true, has_remote: true, branch: "main", branches: ["main"], clone: null },
      { id: "r2", name: "orbyn-planner", path: "/w/r2", primary: false, trusted: true, is_git: true, has_remote: true, branch: "main", branches: ["main"], clone: null },
    ]);
    await open();
    expect(document.querySelector(".pull-sub")).toHaveTextContent("#142 · orbyn-planner");
    const status = document.querySelector(".pull-status")!;
    expect(within(status as HTMLElement).getByText("Repository")).toBeInTheDocument();
    expect(within(status as HTMLElement).getByText("orbyn-planner")).toBeInTheDocument();
    expect(document.querySelector(".pull-merge-hint")).toHaveTextContent(
      "Merge and Review act on orbyn-planner only; the other repositories’ pull requests in this thread are not touched.",
    );
  });

  it("marks viewed files with that repository's repo_id", async () => {
    vi.mocked(pullsApi.files).mockResolvedValue([
      { path: "auth/redirect.ts", previous_path: null, status: "modified", additions: 2, deletions: 1, patch: null, viewed: false, viewed_synced: false },
    ]);
    const setViewed = vi.spyOn(pullsApi, "setViewed").mockResolvedValue(undefined);
    await open();
    fireEvent.click(screen.getByRole("tab", { name: /^Files changed/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    fireEvent.click(screen.getByRole("checkbox", { name: "Viewed auth/redirect.ts" }));
    expect(setViewed).toHaveBeenCalledWith("p", 142, ["auth/redirect.ts"], true, "r2");
  });
});

it("keeps denied Azure checks distinct from a successful empty read, and links to the same PR", async () => {
  const url = "https://dev.azure.com/org/Tools/_git/app/pullrequest/142";
  vi.mocked(pullsApi.checks).mockRejectedValue(new ApiFailure("denied", "Denied", 403));
  await show({ ...detail({ url }), forge: "azure", capabilities: ["merge", "base", "draft"] });
  expect(screen.getByText("Checks unavailable")).toBeVisible();
  expect(screen.getByText(/Check your account and permissions/)).toBeVisible();
  expect(screen.getByRole("link", { name: "Open in Azure DevOps" })).toHaveAttribute("href", url);
  expect(screen.queryByText("No checks")).toBeNull();
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "More actions" }));
  expect(screen.getByText("Change base branch")).toBeVisible();
  expect(screen.queryByText("Delete branch")).toBeNull();
  expect(screen.queryByText("Update with rebase")).toBeNull();
});

it("retries unavailable Forgejo evidence without presenting unsupported mutations", async () => {
  const url = "https://code.example.org/forge/o/r/pulls/142";
  vi.mocked(pullsApi.checks).mockRejectedValueOnce(new ApiFailure("unavailable", "Timeout", 503)).mockResolvedValue([]);
  await show({ ...detail({ url, checks: null }), forge: "forgejo", capabilities: ["merge"] });
  expect(screen.getByRole("link", { name: "Open in Forgejo" })).toHaveAttribute("href", url);
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  expect(pullsApi.checks).toHaveBeenLastCalledWith("p", 142, expect.any(AbortSignal), undefined, true, "abc");
  expect(screen.getByText("No checks")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Change reviewers" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "More actions" }));
  expect(screen.queryByText("Convert to draft")).toBeNull();
  expect(screen.queryByText("Update branch")).toBeNull();
});

it("forces a scoped read for each displayed commit and disables merge until that commit's checks arrive", async () => {
  const stop = startDataRefresh();
  try {
    const host = { ...detail({ url: "https://code.example.org/o/r/pulls/142" }), forge: "forgejo", capabilities: ["merge"] };
    const passing = { ...checks[0]!, name: "Old commit" };
    vi.mocked(pullsApi.checks).mockResolvedValue([passing]);
    await show(host);
    expect(pullsApi.checks).toHaveBeenLastCalledWith("p", 142, expect.any(AbortSignal), undefined, true, "abc");
    expect(screen.getByText("Old commit")).toBeVisible();
    expect(merge()).toBeEnabled();

    let finish!: (rows: PullCheck[]) => void;
    vi.mocked(pullsApi.checks).mockImplementation(async (_project, _number, _signal, _repo, force) =>
      force ? new Promise<PullCheck[]>((resolve) => { finish = resolve; }) : [passing]);
    vi.mocked(pullsApi.detail).mockResolvedValue({ ...host, head_sha: "new-sha" });
    act(() => dataChanged("pull:p:142"));
    await act(async () => void (await vi.advanceTimersByTimeAsync(COALESCE_MS)));
    expect(pullsApi.checks).toHaveBeenCalledWith("p", 142, expect.any(AbortSignal), undefined, false, "abc");
    expect(pullsApi.checks).toHaveBeenLastCalledWith("p", 142, expect.any(AbortSignal), undefined, true, "new-sha");
    expect(screen.queryByText("Old commit")).toBeNull();
    expect(merge()).toBeDisabled();
    await act(async () => finish([{ ...passing, name: "New commit", state: "fail" }]));
    expect(screen.getByText("New commit")).toBeVisible();
    expect(merge()).toBeDisabled();
  } finally {
    stop();
  }
});

it("displays optional Azure policies and their builds without making them merge gates", async () => {
  const host = { ...detail({ url: "https://dev.azure.com/acme/tools/_git/web/pullrequest/142" }), forge: "azure", capabilities: ["merge"] };
  vi.mocked(pullsApi.checks).mockResolvedValue([
    { ...checks[0]!, name: "Required validation", blocking: true },
    { ...checks[0]!, name: "Docs review", blocking: false, state: "fail" },
    { ...checks[0]!, name: "Docs build", blocking: false, state: "pending" },
  ]);
  await show(host);
  expect(screen.getByText("Docs review (optional)")).toBeVisible();
  expect(screen.getByText("Docs build (optional)")).toBeVisible();
  expect(merge()).toBeEnabled();
});

it("refreshes the detail before fetching checks after a head mismatch", async () => {
  const host = { ...detail({ url: "https://dev.azure.com/acme/tools/_git/web/pullrequest/142" }), forge: "azure", capabilities: ["merge"] };
  vi.mocked(pullsApi.checks).mockRejectedValueOnce(new ApiFailure("pull_head_changed", "Changed", 409)).mockResolvedValue([]);
  await show(host);
  expect(merge()).toBeDisabled();
  vi.mocked(pullsApi.detail).mockResolvedValue({ ...host, head_sha: "latest" });
  fireEvent.click(screen.getByRole("button", { name: "Refresh pull request" }));
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  expect(pullsApi.detail).toHaveBeenLastCalledWith("p", 142, expect.any(AbortSignal), { priority: "foreground" }, true);
  expect(pullsApi.checks).toHaveBeenLastCalledWith("p", 142, expect.any(AbortSignal), undefined, true, "latest");
  expect(merge()).toBeEnabled();
});

it("keeps the legacy GitHub checks request and file review progress when a daemon omits provider metadata", async () => {
  await show({ ...detail(), changed_files: 1 });
  expect(pullsApi.checks).toHaveBeenCalledWith("p", 142, expect.any(AbortSignal));
  fireEvent.click(screen.getByRole("tab", { name: /^Files changed/ }));
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  expect(screen.getByRole("status")).toHaveTextContent("0 of 1 files viewed");
  expect(screen.getByRole("checkbox", { name: "Viewed auth/redirect.ts" })).toBeEnabled();
});

it("omits Review on the forge in the review revision notice when a scoped host link fails validation", async () => {
  await show({ ...detail({ url: "http://evil.example/pullrequest/142" }), forge: "azure", head_sha: null });
  const notice = screen.getByRole("region", { name: "Review revision" });
  expect(within(notice).queryByRole("link", { name: "Review on the forge" })).toBeNull();
});

it.each(["azure", "forgejo", "github", "gitlab"])("shows native Azure Boards only for Azure PRs (%s)", async (forge) => {
  await show({ ...detail(), forge });
  expect(!!screen.queryByRole("button", { name: "Azure Boards" })).toBe(forge === "azure");
});
