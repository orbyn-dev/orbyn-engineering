import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useLayoutEffect, useState, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullRequestDetail } from "../../../api/types";
import { forgetKept } from "../../../lib/keptData";
import { useWorkspace } from "../../../product/state/workspace";
import { PullCode, unifiedPatch } from "./PullCode";
import { PullDetail } from "./PullDetail";
import { usePullReview } from "./usePullReview";
import { PullPageHead, pullDetailError, pullDetailLoading, pullMenuItems, TitleForm } from "./PullDetailParts";
import { withRepoMergeHint } from "./pullRepo";
import { createPullsServer, makePullDetail } from "./support/fakePullsServer";

const pull = (over: Record<string, unknown> = {}) => ({
  number: 7,
  title: "Fix login redirect",
  url: "https://github.com/o/r/pull/7",
  state: "open",
  head: "fix/login",
  base: "main",
  author: "riley",
  draft: false,
  updated_at: null,
  labels: [],
  review_state: null,
  checks_state: null,
  ...over,
}) as PullRequestDetail["pull"];

const current = (over: Record<string, unknown> = {}) =>
  ({
    pull: pull(),
    body: "",
    checks: null,
    comments: null,
    mergeable: "mergeable",
    reviewers: [],
    head_sha: null,
    base_sha: null,
    additions: null,
    deletions: null,
    changed_files: null,
    maintainer_can_modify: null,
    auto_merge: false,
    ...over,
  }) as PullRequestDetail;

const menu = (over: Partial<Parameters<typeof pullMenuItems>[0]> = {}) =>
  pullMenuItems({
    page: true,
    pull: pull(),
    current: current(),
    open: true,
    forge: "GitHub",
    connection: null,
    setEditing: vi.fn(),
    setConfirm: vi.fn(),
    setChangingBase: vi.fn(),
    work: vi.fn(async () => undefined),
    update: vi.fn(async () => undefined),
    act: vi.fn(async () => undefined),
    checkout: vi.fn(async () => undefined),
    ...over,
  });

const pick = (label: string, items: ReturnType<typeof menu>) => {
  const item = items.find((one) => one.label === label);
  if (!item) throw new Error(`No menu item named ${label}: ${items.map((one) => one.label).join(", ")}`);
  item.onSelect?.();
  return item;
};

beforeEach(() => {
  vi.spyOn(window, "open").mockImplementation(() => null);
});
afterEach(() => vi.restoreAllMocks());

it("never flashes a missing commit on first load and keeps changed and stale reviews blocked", async () => {
  const user = userEvent.setup();
  const commits = vi.fn();
  function Review({ detail }: { detail: PullRequestDetail | null }) {
    const { review, reviewNotice } = usePullReview(detail, vi.fn(), [], vi.fn(), vi.fn());
    // Capture the first commit before the passive effect records the initial head.
    useLayoutEffect(() => { commits(review.head, Boolean(reviewNotice)); });
    return (
      <>
        {reviewNotice}
        <button disabled={!review.head} onClick={() => review.reject(new ApiFailure("pull_head_changed", "Changed", 409))}>Submit</button>
      </>
    );
  }
  const { rerender } = render(<Review detail={null} />);
  const submit = screen.getByRole("button", { name: "Submit" });
  commits.mockClear();
  rerender(<Review detail={current({ head_sha: "abc" })} />);
  expect(commits).toHaveBeenNthCalledWith(1, undefined, false);
  expect(submit).toBeEnabled();

  rerender(<Review detail={current({ head_sha: "def" })} />);
  expect(screen.getByRole("alert")).toHaveTextContent("This pull request changed");
  expect(submit).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "I reviewed def" }));
  await user.click(submit);
  expect(submit).toBeDisabled();
  expect(screen.getByRole("button", { name: "Refresh review" })).toBeVisible();

  rerender(<Review key="missing" detail={current()} />);
  expect(screen.getByRole("alert")).toHaveTextContent("Review unavailable until the current commit is known.");
  expect(screen.getByRole("button", { name: "Submit" })).toBeDisabled();
});

describe("the pull request page head", () => {
  it("puts the title, crew mark, sub line and actions in the page bar", () => {
    render(
      <PullPageHead
        title={<h1>Fix login redirect</h1>}
        mark={<span>Crew run</span>}
        sub="#7 · Orbyn"
        actions={<button type="button">Open on GitHub</button>}
      />,
    );
    expect(screen.getByRole("heading", { name: "Fix login redirect" })).toBeInTheDocument();
    expect(screen.getByText("Crew run")).toBeInTheDocument();
    expect(screen.getByText("#7 · Orbyn")).toHaveClass("pull-sub");
    expect(screen.getByRole("button", { name: "Open on GitHub" })).toBeInTheDocument();
  });
});

describe("the More actions menu", () => {
  it("pr-detail-menu: offers every page and open-pull-request action, and each one sends its call", async () => {
    const setEditing = vi.fn();
    const setConfirm = vi.fn();
    const setChangingBase = vi.fn();
    const work = vi.fn(async () => undefined);
    const update = vi.fn(async () => undefined);
    const act = vi.fn(async () => undefined);
    const checkout = vi.fn(async () => undefined);
    const items = menu({
      current: current({
        capabilities: ["draft", "base", "update_branch", "rebase", "maintainer_edits", "delete_branch"],
        maintainer_can_modify: false,
      }),
      setEditing,
      setConfirm,
      setChangingBase,
      work,
      update,
      act,
      checkout,
    });
    expect(items.map((item) => item.label)).toEqual([
      "Edit title",
      "Work on this",
      "Open on GitHub",
      "Close pull request",
      "Convert to draft",
      "Change base branch",
      "Update branch",
      "Update with rebase",
      "Allow maintainer edits",
      "Check out here",
      "Check out in a worktree",
      "Delete branch",
    ]);
    expect(items.find((item) => item.label === "Delete branch")?.destructive).toBe(true);

    pick("Edit title", items);
    pick("Work on this", items);
    pick("Open on GitHub", items);
    pick("Close pull request", items);
    pick("Convert to draft", items);
    pick("Change base branch", items);
    pick("Update branch", items);
    pick("Update with rebase", items);
    pick("Allow maintainer edits", items);
    pick("Check out here", items);
    pick("Check out in a worktree", items);
    pick("Delete branch", items);
    await Promise.resolve();

    expect(setEditing).toHaveBeenCalledWith("Fix login redirect");
    expect(work).toHaveBeenCalledTimes(1);
    expect(window.open).toHaveBeenCalledWith("https://github.com/o/r/pull/7", "_blank", "noreferrer");
    expect(setConfirm).toHaveBeenCalledWith("close");
    expect(update).toHaveBeenCalledWith({ draft: true }, "Converted to draft");
    expect(setChangingBase).toHaveBeenCalledWith(true);
    expect(act).toHaveBeenCalledWith("update_branch", "Branch updated");
    expect(act).toHaveBeenCalledWith("rebase", "Branch rebased");
    expect(update).toHaveBeenCalledWith({ maintainer_can_modify: true }, "Maintainer edits changed");
    expect(checkout).toHaveBeenCalledWith(false);
    expect(checkout).toHaveBeenCalledWith(true);
    expect(setConfirm).toHaveBeenLastCalledWith("delete_branch");
  });

  it("offers Ready for review and Stop maintainer edits where those are what the state allows", () => {
    const update = vi.fn(async () => undefined);
    const items = menu({ pull: pull({ draft: true }), current: current({ maintainer_can_modify: true }), update });
    expect(items.map((item) => item.label)).toContain("Ready for review");
    expect(items.map((item) => item.label)).toContain("Stop maintainer edits");
    expect(items.map((item) => item.label)).not.toContain("Convert to draft");
    expect(items.map((item) => item.label)).not.toContain("Change base branch");
    pick("Ready for review", items);
    expect(update).toHaveBeenCalledWith({ draft: false }, "Ready for review");
  });

  it("leaves the page actions out of the side panel and keeps the open and checkout actions", () => {
    const act = vi.fn(async () => undefined);
    const items = menu({ page: false, pull: pull({ state: "merged" }), open: false, act });
    expect(items.map((item) => item.label)).toEqual([
      "Check out here",
      "Check out in a worktree",
      "Revert changes",
      "Delete branch",
    ]);
    const actItems = menu({ page: false, act });
    pick("Revert changes", items);
    pick("Update branch", actItems);
    expect(act).toHaveBeenCalledWith("revert", "Revert opened");
    expect(act).toHaveBeenCalledWith("update_branch", "Branch updated");
  });

  it("falls back to Open in browser for an unnamed host, and disables it while offline", () => {
    const items = menu({ forge: "The host", connection: "offline" });
    const open = items.find((item) => item.label === "Open in browser");
    expect(open?.disabled).toBe(true);
    expect(items.map((item) => item.label)).toContain("Open in browser");
  });
});

function Rename({ update }: { update: (change: { title: string }, done: string) => Promise<void> }) {
  const [editing, setEditing] = useState<string | null>("Old title");
  return <TitleForm editing={editing} setEditing={setEditing} update={update} />;
}

describe("renaming the pull request", () => {
  it("submits the new title and closes the form", async () => {
    const update = vi.fn(async () => undefined);
    const user = userEvent.setup();
    render(<Rename update={update} />);
    const input = screen.getByRole("textbox", { name: "Title" });
    await user.clear(input);
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    await user.type(input, "New title");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(update).toHaveBeenCalledWith({ title: "New title" }, "Title saved");
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(""));
  });

  it("cancels without saving", async () => {
    const update = vi.fn(async () => undefined);
    const user = userEvent.setup();
    render(<Rename update={update} />);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("");
    expect(update).not.toHaveBeenCalled();
  });
});

describe("the loading page", () => {
  const pageHead = (title: ReactNode) => <header>{title}</header>;

  it("pr-detail-loading: draws the page frame and its disabled tabs", () => {
    render(pullDetailLoading({ page: true, number: 12, pageHead }));
    expect(screen.getByRole("article", { name: "Pull request #12" })).toBeInTheDocument();
    const tabs = screen.getAllByRole("button", { hidden: true });
    expect(tabs.map((button) => button.textContent)).toEqual([
      "Summary",
      "Guide",
      "Conversation",
      "Files changed",
      "Checks",
    ]);
    expect(tabs.every((button) => button.hasAttribute("disabled"))).toBe(true);
    expect(screen.getByRole("status", { name: "Loading pull request" })).toBeInTheDocument();
  });

  it("draws a plain loading row in the side panel", () => {
    render(pullDetailLoading({ page: false, number: 12, pageHead }));
    expect(screen.queryByRole("article")).toBeNull();
    expect(screen.getByRole("status")).toHaveTextContent("Loading pull request");
  });
});

describe("the error page", () => {
  const pageHead = (title: ReactNode) => <header>{title}</header>;
  const failure = new ApiFailure("bad_gateway", "GitHub did not answer.", 502);

  it("asks a signed-out person to sign in, and sends them to source control settings", async () => {
    const user = userEvent.setup();
    render(
      <div>
        {pullDetailError({
          page: true,
          number: 12,
          pageHead,
          signedOut: true,
          forgeLabel: "GitHub",
          failure,
          onRetry: vi.fn(),
        })}
      </div>,
    );
    expect(screen.getByRole("heading", { name: "Pull request #12" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Sign in to GitHub" })).toBeInTheDocument();
    expect(screen.getByText(/Your GitHub sign-in ended/)).toHaveTextContent("pull request #12");
    await user.click(screen.getByRole("button", { name: "Sign in to GitHub" }));
    expect(window.location.hash).toBe("#/settings/source-control?tab=forges");
  });

  it("offers Try again and optional Back to pull requests when the forge did not answer", async () => {
    const onRetry = vi.fn();
    const onBack = vi.fn();
    const user = userEvent.setup();
    render(<div>{pullDetailError({ page: true, number: 12, pageHead, signedOut: false, forgeLabel: "GitHub", failure, onRetry, onBack })}</div>);
    expect(screen.getByText("Couldn’t load details.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Back to pull requests" }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("draws the compact error row in the side panel, with the failure and Retry", async () => {
    const onRetry = vi.fn();
    const user = userEvent.setup();
    render(<div>{pullDetailError({ page: false, number: 12, pageHead, signedOut: false, forgeLabel: "GitHub", failure, onRetry })}</div>);
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("Couldn't load this pull request");
    expect(alert).toHaveTextContent("GitHub did not answer.");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });
});

describe("pull detail polish regressions (UX-021)", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    forgetKept();
  });

  it("counts review threads in Conversation and omits No activity yet when threads exist", async () => {
    const server = createPullsServer();
    server.detail = makePullDetail();
    server.details = { details: [{ project_id: "p", number: 142, comment_count: 12 } as never], paused: [] };
    server.timeline = [];
    server.conversation = {
      comments: [],
      threads: [
        { id: "th1", path: "auth/redirect.ts", line: 15, resolved: false, comments: [{ id: "rc1", kind: "review", author: "sam", body: "Check edge case", created_at: null, path: "auth/redirect.ts", line: 15 }] },
        { id: "th2", path: "auth/redirect.test.ts", line: 8, resolved: true, comments: [{ id: "rc2", kind: "review", author: "riley", body: "Added test", created_at: null, path: "auth/redirect.test.ts", line: 8 }] },
      ],
    };
    const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    expect(screen.getByRole("tab", { name: "Conversation · 12" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await flush();
    await flush();
    expect(screen.getByRole("tab", { name: "Conversation · 2" })).toBeInTheDocument();
    expect(screen.getByText("auth/redirect.ts:15")).toBeInTheDocument();
    expect(screen.queryByText("No activity yet.")).toBeNull();
  });

  it("scopes the multi-repo in-this-thread merge hint to thread-linked PRs and ensures a terminal period", () => {
    expect(withRepoMergeHint({ enabled: true, hint: "No conflicts" }, "orbyn-planner", true).hint).toBe(
      "No conflicts. Merge and Review act on orbyn-planner only; the other repositories’ pull requests in this thread are not touched.",
    );
    expect(withRepoMergeHint({ enabled: true, hint: "No conflicts" }, "orbyn-planner", false).hint).toBe(
      "No conflicts. Merge and Review act on orbyn-planner only.",
    );
    expect(withRepoMergeHint({ enabled: true, hint: "Blocked by checks." }, "orbyn-planner", false).hint).toBe(
      "Blocked by checks. Merge and Review act on orbyn-planner only.",
    );
    expect(withRepoMergeHint({ enabled: true, hint: "No conflicts" }, null, true)).toEqual({ enabled: true, hint: "No conflicts" });
  });

  it("renders old and new line numbers in Unified diff view", async () => {
    useWorkspace.setState({ projects: { status: "ready", data: [{ id: "p", name: "proj", path: "/p", trusted: true }], error: null } } as never);
    vi.spyOn(pullsApi, "revisions").mockResolvedValue([]);
    vi.spyOn(pullsApi, "projectRepos").mockResolvedValue([]);
    vi.spyOn(pullsApi, "files").mockResolvedValue([
      {
        path: "auth/login.ts",
        previous_path: null,
        status: "modified",
        additions: 2,
        deletions: 1,
        patch: "@@ -10,3 +10,4 @@\n const a = 1\n-const b = 2\n+const b = 3\n+const c = 4\n return a",
        viewed: false,
        viewed_synced: false,
      },
    ]);
    render(<PullCode projectId="p" number={7} onReviewed={vi.fn()} />);
    const table = await screen.findByRole("table", { name: "Changes in auth/login.ts" });
    const pairs = [...within(table).getAllByRole("row")].map((row) => [
      row.querySelector('.pull-patch-num[data-side="old"]')?.textContent ?? "",
      row.querySelector('.pull-patch-num[data-side="new"]')?.textContent ?? "",
    ]);
    expect(pairs).toEqual([
      ["", ""],
      ["10", "10"],
      ["11", ""],
      ["", "11"],
      ["", "12"],
      ["12", "13"],
    ]);
  });

  it("does not double-count shared comment IDs on Azure DevOps, GitLab, or Forgejo", async () => {
    const server = createPullsServer();
    server.detail = makePullDetail();
    server.details = { details: [{ project_id: "p", number: 142, comment_count: 3 } as never], paused: [] };
    server.timeline = [
      { id: "10-1", kind: "commented", actor: "sam", created_at: null, text: "First note" },
      { id: "10-2", kind: "commented", actor: "riley", created_at: null, text: "Reply" },
      { id: "99", kind: "review", actor: "ada", created_at: null, text: "Looks good" },
    ];
    server.conversation = {
      comments: [{ id: "review:99", kind: "review", author: "ada", body: "Looks good", created_at: null, path: null, line: null }],
      threads: [
        {
          id: "10",
          path: "auth/redirect.ts",
          line: 15,
          resolved: false,
          comments: [
            { id: "10-1", kind: "note", author: "sam", body: "First note", created_at: null, path: "auth/redirect.ts", line: 15 },
            { id: "10-2", kind: "note", author: "riley", body: "Reply", created_at: null, path: "auth/redirect.ts", line: 15 },
          ],
        },
      ],
    };
    const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await flush();
    await flush();
    expect(screen.getByRole("tab", { name: "Conversation · 3" })).toBeInTheDocument();
  });

  it("adds distinct GitHub review thread comments to timeline events without double-counting shared issue comments", async () => {
    const server = createPullsServer();
    server.detail = makePullDetail();
    server.details = { details: [{ project_id: "p", number: 142, comment_count: 3 } as never], paused: [] };
    server.timeline = [
      { id: "c1", kind: "commented", actor: "sam", created_at: null, text: "Issue comment" },
      { id: "k1", kind: "committed", actor: "riley", created_at: null, text: "Fix redirect" },
    ];
    server.conversation = {
      comments: [{ id: "c1", kind: "issue", author: "sam", body: "Issue comment", created_at: null, path: null, line: null }],
      threads: [
        { id: "th1", path: "auth/redirect.ts", line: 15, resolved: false, comments: [{ id: "rc1", kind: "review", author: "sam", body: "Nit", created_at: null, path: "auth/redirect.ts", line: 15 }] },
        { id: "th2", path: "auth/redirect.test.ts", line: 8, resolved: true, comments: [{ id: "rc2", kind: "review", author: "riley", body: "Done", created_at: null, path: "auth/redirect.test.ts", line: 8 }] },
      ],
    };
    const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await flush();
    await flush();
    expect(screen.getByRole("tab", { name: "Conversation · 4" })).toBeInTheDocument();
  });

  it("holds the fallback Conversation count while either parallel read is still loading", async () => {
    const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });
    // Case A: activity resolves early with 1 event while conversation is still in flight.
    const serverA = createPullsServer();
    serverA.detail = makePullDetail();
    serverA.details = { details: [{ project_id: "p", number: 142, comment_count: 12 } as never], paused: [] };
    serverA.timeline = [{ id: "e1", kind: "committed", actor: "ada", created_at: null, text: "Commit" }];
    const pendingConv = serverA.defer("GET", "/api/projects/p/pulls/142/comments", { once: true });
    const viewA = render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await flush();
    await flush();
    expect(screen.getByRole("tab", { name: "Conversation · 12" })).toBeInTheDocument();
    pendingConv.resolveJson({
      comments: [],
      threads: [{ id: "th1", path: "a.ts", line: 4, resolved: false, comments: [{ id: "rc1", kind: "review", author: "sam", body: "Note", created_at: null, path: "a.ts", line: 4 }] }],
    });
    await flush();
    await flush();
    expect(screen.getByRole("tab", { name: "Conversation · 2" })).toBeInTheDocument();
    viewA.unmount();
    forgetKept();

    // Case B: conversation resolves empty while activity is still in flight.
    const serverB = createPullsServer();
    serverB.detail = makePullDetail();
    serverB.details = { details: [{ project_id: "p", number: 142, comment_count: 12 } as never], paused: [] };
    serverB.conversation = { comments: [], threads: [] };
    const pendingTimeline = serverB.defer("GET", "/api/projects/p/pulls/142/timeline", { once: true });
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: /^Conversation/ }));
    await flush();
    await flush();
    expect(screen.getByRole("tab", { name: "Conversation · 12" })).toBeInTheDocument();
    pendingTimeline.resolveJson([{ id: "e1", kind: "commented", actor: "sam", created_at: null, text: "Hi" }]);
    await flush();
    await flush();
    expect(screen.getByRole("tab", { name: "Conversation · 1" })).toBeInTheDocument();
  });

  it("ignores No newline at end of file lines when numbering unified diff rows", () => {
    const rows = unifiedPatch("@@ -1,2 +1,2 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file");
    expect(rows.map((row) => [row.line.kind, row.oldNo, row.newNo])).toEqual([
      ["hunk", null, null],
      ["del", 1, null],
      ["meta", null, null],
      ["add", null, 1],
      ["meta", null, null],
    ]);
  });

  it("cancels TitleForm on Escape, guards duplicate saves, and restores Edit title focus in panel", async () => {
    let finish!: () => void;
    const update = vi.fn(() => new Promise<void>((r) => { finish = r; }));
    const setEditing = vi.fn();
    const parentKey = vi.fn();
    const user = userEvent.setup();
    const view = render(<div onKeyDown={parentKey}><TitleForm editing="Rename me" setEditing={setEditing} update={update} /></div>);
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(setEditing).toHaveBeenCalledWith(null);
    expect(parentKey).not.toHaveBeenCalled();

    const save = screen.getByRole("button", { name: "Save" });
    await user.click(save);
    await user.click(save);
    expect(update).toHaveBeenCalledTimes(1);
    expect(save).toBeDisabled();
    await act(async () => { finish(); });
    view.unmount();

    const server = createPullsServer();
    server.detail = makePullDetail();
    render(<PullDetail layout="panel" projectId="p" number={142} />);
    await user.click(await screen.findByRole("button", { name: "Edit title" }));
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.getByRole("button", { name: "Edit title" })).toHaveFocus();
  });

  it("cancels diff line comment on Escape and restores line button focus on cancel, add, and discard", async () => {
    vi.spyOn(pullsApi, "revisions").mockResolvedValue([]);
    vi.spyOn(pullsApi, "files").mockResolvedValue([
      { path: "auth/login.ts", previous_path: null, status: "modified", additions: 1, deletions: 0, patch: "@@ -1,1 +1,2 @@\n const a = 1\n+const b = 2", viewed: false, viewed_synced: false },
    ]);
    const parentKey = vi.fn();
    const user = userEvent.setup();
    render(<div onKeyDown={parentKey}><PullCode projectId="p" number={7} onReviewed={vi.fn()} /></div>);
    const lineBtn = await screen.findByRole("button", { name: "Comment on line 1 of auth/login.ts" });

    await user.click(lineBtn);
    expect(screen.getByRole("textbox", { name: "Comment for line 1" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("textbox", { name: "Comment for line 1" })).toBeNull();
    expect(lineBtn).toHaveFocus();
    expect(parentKey).not.toHaveBeenCalled();

    await user.click(lineBtn);
    await user.type(screen.getByRole("textbox", { name: "Comment for line 1" }), "Nit");
    await user.click(screen.getByRole("button", { name: "Add to review" }));
    expect(lineBtn).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Discard comment on line 1" }));
    expect(lineBtn).toHaveFocus();
  });
});
