import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pullsApi } from "../../../api/pulls";
import { ApiFailure } from "../../../api/client";
import type { PullCheck, PullRequestDetail } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { resetMergeOptions } from "../model/mergeOptions";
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

const detail = (over: Record<string, unknown> = {}, extra: Record<string, unknown> = {}): PullRequestDetail =>
  ({
    pull: pull(over),
    body: "Login now returns people back.",
    checks: [],
    comments: [],
    mergeable: "mergeable",
    reviewers: ["sam"],
    head_sha: "abc",
    base_sha: "def",
    additions: 4,
    deletions: 3,
    changed_files: 2,
    maintainer_can_modify: null,
    auto_merge: false,
    ...extra,
  }) as PullRequestDetail;

const checks: PullCheck[] = [{ name: "lint", state: "pass", url: null, workflow: null, description: null }];

const flush = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));
const toasts = () => useUi.getState().toasts.map((toast) => toast.text);

const show = async (response: PullRequestDetail, layout: "page" | "panel" = "page", props: { onClose?(): void; onOpen?(number: number): void } = {}) => {
  vi.mocked(pullsApi.detail).mockImplementation(() => Promise.resolve(response));
  render(<PullDetail layout={layout} projectId="p" number={142} {...props} />);
  await flush();
  await flush();
};

const openMenu = () => fireEvent.click(screen.getByRole("button", { name: "More actions" }));
const choose = (name: string) => fireEvent.click(screen.getByRole("menuitem", { name }));

beforeEach(() => {
  vi.useFakeTimers();
  window.location.hash = "";
  resetMergeOptions();
  useUi.setState({ toasts: [] });
  useConnection.setState({ offline: false, serviceDown: false });
  vi.spyOn(pullsApi, "detail");
  vi.spyOn(pullsApi, "checks").mockResolvedValue(checks);
  vi.spyOn(pullsApi, "breakdown").mockResolvedValue({ files: 1n, added: 1n, modified: 0n, deleted: 0n, renamed: 0n, additions: 3n, deletions: 0n });
  vi.spyOn(pullsApi, "linkedThreads").mockResolvedValue([]);
  vi.spyOn(pullsApi, "files").mockResolvedValue([]);
  vi.spyOn(pullsApi, "details").mockResolvedValue({ details: [], paused: [] });
  vi.spyOn(pullsApi, "forges").mockResolvedValue([{ id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: true, enabled: true, accounts: ["me"], viewer: "me", problem: null }]);
  vi.spyOn(pullsApi, "stack").mockResolvedValue({ layers: [], position: 0 } as never);
  vi.spyOn(pullsApi, "reviewerCandidates").mockResolvedValue([]);
  vi.spyOn(pullsApi, "labelCandidates").mockResolvedValue([]);
  vi.spyOn(pullsApi, "update").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "mergeMethodSetting").mockResolvedValue(null);
  vi.spyOn(pullsApi, "timeline").mockResolvedValue([]);
  useWorkspace.setState({ engines: { status: "ready", data: [], error: null } } as never);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.location.hash = "";
});

describe("the page's More actions menu", () => {
  it("renames the pull request from the menu, and Cancel leaves the title alone", async () => {
    await show(detail());
    openMenu();
    choose("Edit title");
    const field = screen.getByRole("textbox", { name: "Title" });
    expect(field).toHaveValue("Return to the page people came from");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "Title" })).toBeNull();
    expect(pullsApi.update).not.toHaveBeenCalled();
    openMenu();
    choose("Edit title");
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "Go back to the origin" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await flush();
    expect(pullsApi.update).toHaveBeenCalledWith("p", 142, { title: "Go back to the origin" });
    expect(toasts()).toContain("Title saved");
  });

  it("converts to a draft and says so", async () => {
    await show(detail());
    openMenu();
    choose("Convert to draft");
    await flush();
    expect(pullsApi.update).toHaveBeenCalledWith("p", 142, { draft: true });
    expect(toasts()).toContain("Converted to draft");
  });

  it("updates the branch, and rebases", async () => {
    await show(detail());
    openMenu();
    choose("Update branch");
    await flush();
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "update_branch");
    expect(toasts()).toContain("Branch updated");
    openMenu();
    choose("Update with rebase");
    await flush();
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "rebase");
    expect(toasts()).toContain("Branch rebased");
  });

  it("toggles maintainer edits from what the service says now", async () => {
    await show(detail({}, { maintainer_can_modify: true }));
    openMenu();
    choose("Stop maintainer edits");
    await flush();
    expect(pullsApi.update).toHaveBeenCalledWith("p", 142, { maintainer_can_modify: false });
    expect(toasts()).toContain("Maintainer edits changed");
  });

  it("says why a write failed and keeps the page", async () => {
    vi.mocked(pullsApi.action).mockRejectedValue(new ApiFailure("conflict", "Branch is protected.", 409));
    await show(detail());
    openMenu();
    choose("Update branch");
    await flush();
    expect(toasts()).toContain("Couldn't do that. Branch is protected.");
    expect(screen.getByRole("heading", { name: "Return to the page people came from" })).toBeInTheDocument();
  });

  it("asks before deleting the branch, and deletes it on the confirmation", async () => {
    await show(detail());
    openMenu();
    choose("Delete branch");
    const dialog = screen.getByRole("dialog", { hidden: true });
    expect(within(dialog).getByText("Delete the branch?")).toBeInTheDocument();
    expect(within(dialog).getByText("fix/login is deleted from the forge.")).toBeInTheDocument();
    expect(pullsApi.action).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete branch" }));
    await flush();
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "delete_branch");
    expect(toasts()).toContain("Branch deleted");
  });

  it("offers Revert changes on a merged pull request only", async () => {
    await show(detail({ state: "merged" }));
    openMenu();
    choose("Revert changes");
    await flush();
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "revert");
    expect(toasts()).toContain("Revert opened");
    expect(screen.queryByRole("menuitem", { name: "Convert to draft" })).toBeNull();
  });

  it("opens the forge page from the menu", async () => {
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    await show(detail());
    openMenu();
    choose("Open on GitHub");
    expect(open).toHaveBeenCalledWith("https://github.com/o/r/pull/142", "_blank", "noreferrer");
  });

  it("reopens a closed pull request from the banner", async () => {
    await show(detail({ state: "closed" }));
    fireEvent.click(screen.getByRole("button", { name: "Reopen" }));
    await flush();
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "reopen");
    expect(toasts()).toContain("Reopened");
  });

  it("starts a thread on this pull request and opens it", async () => {
    const refreshAll = vi.fn(() => Promise.resolve());
    useWorkspace.setState({ engines: { status: "ready", data: [{ id: "claude", name: "Claude Code", installed: true }], error: null }, refreshAll } as never);
    vi.spyOn(pullsApi, "work").mockResolvedValue({ id: "t-9" } as never);
    await show(detail());
    openMenu();
    choose("Work on this");
    await flush();
    expect(pullsApi.work).toHaveBeenCalledWith("p", 142, "claude");
    expect(refreshAll).toHaveBeenCalled();
    expect(window.location.hash).toBe("#/threads/t-9");
  });

  it("asks for an engine first when none is installed", async () => {
    vi.spyOn(pullsApi, "work").mockResolvedValue({ id: "t-9" } as never);
    await show(detail());
    openMenu();
    choose("Work on this");
    await flush();
    expect(pullsApi.work).not.toHaveBeenCalled();
    expect(toasts()).toContain("Install an engine first.");
  });

  it("says why a thread could not start", async () => {
    useWorkspace.setState({ engines: { status: "ready", data: [{ id: "claude", name: "Claude Code", installed: true }], error: null } } as never);
    vi.spyOn(pullsApi, "work").mockRejectedValue(new ApiFailure("busy", "Engine is busy.", 409));
    await show(detail());
    openMenu();
    choose("Work on this");
    await flush();
    expect(toasts()).toContain("Couldn't start a thread. Engine is busy.");
  });

  it("checks the branch out here, in a worktree, and reports a warning or a failure", async () => {
    const checkout = vi.spyOn(pullsApi, "checkout").mockResolvedValue({ branch: "fix/login", warning: null } as never);
    await show(detail());
    openMenu();
    choose("Check out here");
    await flush();
    expect(checkout).toHaveBeenLastCalledWith("p", 142, false);
    expect(toasts()).toContain("Checked out fix/login");
    checkout.mockResolvedValue({ branch: "fix/login", warning: "Local changes were kept." } as never);
    openMenu();
    choose("Check out in a worktree");
    await flush();
    expect(checkout).toHaveBeenLastCalledWith("p", 142, true);
    expect(toasts()).toContain("Local changes were kept.");
    checkout.mockRejectedValue(new ApiFailure("dirty", "Working tree is dirty.", 409));
    openMenu();
    choose("Check out here");
    await flush();
    expect(toasts()).toContain("Couldn't check it out. Working tree is dirty.");
  });
});

describe("the base branch field", () => {
  const field = () => screen.getByRole("textbox", { name: "Base branch" });
  const begin = async () => {
    await show(detail({}, { can_change_base: true }));
    openMenu();
    choose("Change base branch");
  };

  it("saves a new base on Enter", async () => {
    await begin();
    fireEvent.change(field(), { target: { value: " develop " } });
    field().focus();
    fireEvent.keyDown(field(), { key: "Enter" });
    await flush();
    expect(pullsApi.update).toHaveBeenCalledWith("p", 142, { base: "develop" });
    expect(toasts()).toContain("Base branch changed");
  });

  it("sends nothing when the base is unchanged or empty", async () => {
    await begin();
    fireEvent.blur(field());
    await flush();
    expect(pullsApi.update).not.toHaveBeenCalled();
    openMenu();
    choose("Change base branch");
    fireEvent.change(field(), { target: { value: "  " } });
    fireEvent.blur(field());
    await flush();
    expect(pullsApi.update).not.toHaveBeenCalled();
  });

  it("drops the field on Escape", async () => {
    await begin();
    fireEvent.keyDown(field(), { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "Base branch" })).toBeNull();
  });
});

describe("the page's own states", () => {
  it("pr-detail-signedout: offers sign-in when the first read failed and nobody is signed in", async () => {
    vi.mocked(pullsApi.forges).mockResolvedValue([{ id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: false, enabled: true, accounts: [], viewer: undefined, problem: null }]);
    vi.mocked(pullsApi.detail).mockRejectedValue(new ApiFailure("unauthorized", "Not signed in.", 401));
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    expect(screen.getByRole("heading", { name: "Sign in to GitHub" })).toBeInTheDocument();
    expect(screen.getByText("Your GitHub sign-in ended, so Orbyn can’t load pull request #142. Nothing is posted without you.")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Pull request #142" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Not now" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Sign in to GitHub" }));
    expect(window.location.hash).toContain("source-control");
  });

  it("goes back to the list on Not now when there is no history", async () => {
    vi.mocked(pullsApi.forges).mockResolvedValue([{ id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: false, enabled: true, accounts: [], viewer: undefined, problem: null }]);
    vi.mocked(pullsApi.detail).mockRejectedValue(new ApiFailure("unauthorized", "Not signed in.", 401));
    vi.spyOn(window.history, "length", "get").mockReturnValue(1);
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(window.location.hash).toBe("#/pulls");
  });

  it("goes back in history on Not now when there is some", async () => {
    vi.mocked(pullsApi.forges).mockResolvedValue([{ id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: false, enabled: true, accounts: [], viewer: undefined, problem: null }]);
    vi.mocked(pullsApi.detail).mockRejectedValue(new ApiFailure("unauthorized", "Not signed in.", 401));
    vi.spyOn(window.history, "length", "get").mockReturnValue(4);
    const back = vi.spyOn(window.history, "back").mockImplementation(() => undefined);
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(back).toHaveBeenCalled();
  });

  it("opens the merge dialog from the page, and merging sends the merge and says so", async () => {
    const merge = vi.spyOn(pullsApi, "merge").mockResolvedValue(undefined);
    vi.spyOn(pullsApi, "creditsSetting").mockResolvedValue(false as never);
    await show(detail({ review_state: "approved" }));
    fireEvent.click(screen.getByRole("button", { name: /^Merge$/ }));
    await flush();
    const dialog = screen.getByRole("dialog", { hidden: true });
    fireEvent.click(within(dialog).getByRole("button", { name: /^Merge|Confirm merge|Squash and merge/ }));
    await flush();
    expect(merge).toHaveBeenCalledWith("p", 142, expect.objectContaining({ expected_head: "abc" }));
    expect(toasts()).toContain("Merged");
  });

  it("moves between the page tabs with the arrow keys, Home and End", async () => {
    await show(detail());
    const tabs = screen.getAllByRole("tab");
    const selected = () => screen.getAllByRole("tab").find((tab) => tab.getAttribute("aria-selected") === "true");
    tabs[0]!.focus();
    fireEvent.keyDown(tabs[0]!, { key: "End" });
    await flush();
    expect(selected()).toHaveTextContent(/^Checks/);
    fireEvent.keyDown(screen.getAllByRole("tab")[4]!, { key: "ArrowLeft" });
    await flush();
    expect(selected()).toHaveTextContent(/^Files changed/);
    fireEvent.keyDown(screen.getAllByRole("tab")[3]!, { key: "Home" });
    await flush();
    expect(selected()).toHaveTextContent(/^Summary/);
  });

  it("ignores keys that are not tab keys", async () => {
    await show(detail());
    const first = screen.getAllByRole("tab")[0]!;
    first.focus();
    fireEvent.keyDown(first, { key: "a" });
    expect(first).toHaveAttribute("aria-selected", "true");
  });
});

describe("the compact panel", () => {
  it("heads the panel with the state, branches, size and the merge-when-checks-pass note", async () => {
    await show(detail({ draft: true }, { auto_merge: true }), "panel");
    const article = screen.getByRole("article", { name: "Return to the page people came from" });
    expect(within(article).getByText("Draft")).toBeInTheDocument();
    expect(article).toHaveTextContent("#142 · fix/login into main · +4 -3, 2 files · Merges when checks pass");
    expect(within(article).getByRole("link", { name: "Open on the forge" })).toHaveAttribute("href", "https://github.com/o/r/pull/142");
  });

  it("closes itself with the X, and offers no X without a handler", async () => {
    const onClose = vi.fn();
    await show(detail(), "panel", { onClose });
    fireEvent.click(screen.getByRole("button", { name: "Close pull request" }));
    expect(onClose).toHaveBeenCalled();
    cleanup();
    await show(detail(), "panel");
    expect(screen.queryByRole("button", { name: "Close pull request" })).toBeNull();
  });

  it("renames from the pencil, and Save sends the new title", async () => {
    await show(detail(), "panel");
    fireEvent.click(screen.getByRole("button", { name: "Edit title" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "Shorter" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await flush();
    expect(pullsApi.update).toHaveBeenCalledWith("p", 142, { title: "Shorter" });
  });

  it("switches tabs by click and with the keyboard", async () => {
    await show(detail(), "panel");
    const tablist = screen.getByRole("tablist", { name: "Pull request" });
    const tabs = within(tablist).getAllByRole("tab");
    expect(tabs.map((tab) => tab.textContent)).toEqual(["Summary", "Guide", "Timeline", "Code"]);
    expect(tabs[0]).toHaveAttribute("aria-checked", "true");
    tabs[0]!.focus();
    fireEvent.keyDown(tabs[0]!, { key: "ArrowRight" });
    await flush();
    expect(within(tablist).getByRole("tab", { name: "Guide" })).toHaveAttribute("aria-selected", "true");
    fireEvent.click(within(tablist).getByRole("tab", { name: "Summary" }));
    expect(within(tablist).getByRole("tab", { name: "Summary" })).toHaveAttribute("aria-selected", "true");
  });

  it("closes the pull request after a confirmation, and merges from the footer", async () => {
    vi.spyOn(pullsApi, "creditsSetting").mockResolvedValue(false as never);
    await show(detail(), "panel");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    const dialog = screen.getByRole("dialog", { hidden: true });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close pull request" }));
    await flush();
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "close");
    expect(toasts()).toContain("Closed");
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(screen.getByRole("dialog", { hidden: true })).toBeInTheDocument();
  });

  it("disables Merge on a conflict", async () => {
    await show(detail({}, { mergeable: "conflicting" }), "panel");
    expect(screen.getByRole("button", { name: "Merge" })).toBeDisabled();
  });

  it("offers Reopen on a closed pull request and nothing on a merged one", async () => {
    await show(detail({ state: "closed" }), "panel");
    expect(screen.queryByRole("button", { name: "Merge" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Reopen" }));
    await flush();
    expect(pullsApi.action).toHaveBeenCalledWith("p", 142, "reopen");
    cleanup();
    await show(detail({ state: "merged" }), "panel");
    expect(screen.queryByRole("button", { name: "Reopen" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Merge" })).toBeNull();
  });

  it("starts a thread from Work on this", async () => {
    await show(detail(), "panel");
    fireEvent.click(screen.getByRole("button", { name: "Work on this" }));
    await flush();
    expect(toasts()).toContain("Install an engine first.");
  });

  it("opens its menu without the page-only rows", async () => {
    await show(detail(), "panel");
    openMenu();
    const menu = screen.getByRole("menu", { name: "Pull request actions" });
    expect(within(menu).queryByRole("menuitem", { name: "Edit title" })).toBeNull();
    expect(within(menu).getByRole("menuitem", { name: "Convert to draft" })).toBeInTheDocument();
  });

  it("shows a plain loading row while the first read runs, and an error row with a retry when it fails", async () => {
    vi.mocked(pullsApi.detail).mockReturnValue(new Promise(() => {}));
    render(<PullDetail layout="panel" projectId="p" number={142} />);
    expect(screen.getByRole("status")).toHaveTextContent("Loading pull request");
    cleanup();
    vi.mocked(pullsApi.detail).mockRejectedValue(new ApiFailure("bad_gateway", "no", 502));
    render(<PullDetail layout="panel" projectId="p" number={142} />);
    await flush();
    expect(screen.getByText("Couldn't load this pull request")).toBeInTheDocument();
    const before = vi.mocked(pullsApi.detail).mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: /Try again|Retry/ }));
    await flush();
    expect(vi.mocked(pullsApi.detail).mock.calls.length).toBeGreaterThan(before);
  });
});
