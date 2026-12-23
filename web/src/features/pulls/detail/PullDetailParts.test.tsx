import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useLayoutEffect, useState, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { PullRequestDetail } from "../../../api/types";
import { usePullReview } from "./usePullReview";
import { PullPageHead, pullDetailError, pullDetailLoading, pullMenuItems, TitleForm } from "./PullDetailParts";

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
      current: current({ can_change_base: true, maintainer_can_modify: false }),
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

  it("offers Try again when the forge did not answer", async () => {
    const onRetry = vi.fn();
    const user = userEvent.setup();
    render(<div>{pullDetailError({ page: true, number: 12, pageHead, signedOut: false, forgeLabel: "GitHub", failure, onRetry })}</div>);
    expect(screen.getByText("Couldn’t load details.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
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
