import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { dataChanged } from "../../../api/shell";
import { MOTION } from "../../../lib/motion";
import { COALESCE_MS, startDataRefresh } from "../../../lib/dataRefresh";
import type { PullRequestDetail } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { resetMergeOptions } from "../model/mergeOptions";
import { PullDetail } from "./PullDetail";
import {
  createPullsServer,
  type FakePullsServer,
  makeCheck,
  makePullDetail as detail,
  makeRecorder,
  signedOutForge,
} from "./support/fakePullsServer";

const flush = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));
const toasts = () => useUi.getState().toasts.map((toast) => toast.text);

let server: FakePullsServer;

const show = async (
  response: PullRequestDetail,
  layout: "page" | "panel" = "page",
  props: { onClose?(): void; onOpen?(number: number): void } = {},
) => {
  server.detail = response;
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
  server = createPullsServer();
  server.checks = [makeCheck()];
  useWorkspace.setState({ engines: { status: "ready", data: [], error: null } } as never);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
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
    expect(server.calls("PATCH", "/api/projects/p/pulls/142")).toHaveLength(0);
    openMenu();
    choose("Edit title");
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "Go back to the origin" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await flush();
    expect(server.lastCall("PATCH", "/api/projects/p/pulls/142")?.body).toEqual({ title: "Go back to the origin" });
    expect(toasts()).toContain("Title saved");
  });

  it("converts to a draft and says so", async () => {
    await show(detail());
    openMenu();
    choose("Convert to draft");
    await flush();
    expect(server.lastCall("PATCH", "/api/projects/p/pulls/142")?.body).toEqual({ draft: true });
    expect(toasts()).toContain("Converted to draft");
  });

  it("updates the branch, and rebases", async () => {
    await show(detail());
    openMenu();
    choose("Update branch");
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/action")?.body).toEqual({ action: "update_branch" });
    expect(toasts()).toContain("Branch updated");
    openMenu();
    choose("Update with rebase");
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/action")?.body).toEqual({ action: "rebase" });
    expect(toasts()).toContain("Branch rebased");
  });

  it("toggles maintainer edits from what the service says now", async () => {
    await show(detail({}, { maintainer_can_modify: true }));
    openMenu();
    choose("Stop maintainer edits");
    await flush();
    expect(server.lastCall("PATCH", "/api/projects/p/pulls/142")?.body).toEqual({ maintainer_can_modify: false });
    expect(toasts()).toContain("Maintainer edits changed");
  });

  it("says why a write failed and keeps the page", async () => {
    server.fail("POST", "/api/projects/p/pulls/142/action", 409, "conflict", "Branch is protected.");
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
    expect(server.calls("POST", "/api/projects/p/pulls/142/action")).toHaveLength(0);
    await flush(); fireEvent.click(within(dialog).getByRole("button", { name: "Delete branch" }));
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/action")?.body).toEqual({ action: "delete_branch" });
    expect(toasts()).toContain("Branch deleted");
  });

  it("offers Revert changes on a merged pull request only", async () => {
    await show(detail({ state: "merged" }));
    openMenu();
    choose("Revert changes");
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/action")?.body).toEqual({ action: "revert" });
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
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/action")?.body).toEqual({ action: "reopen" });
    expect(toasts()).toContain("Reopened");
  });

  it("starts a thread on this pull request and opens it", async () => {
    const refreshAll = makeRecorder(() => Promise.resolve());
    useWorkspace.setState({ engines: { status: "ready", data: [{ id: "claude", name: "Claude Code", installed: true }], error: null }, refreshAll } as never);
    server.workResult = { id: "t-9" };
    await show(detail());
    openMenu();
    choose("Work on this");
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/work")?.body).toEqual({ engine: "claude" });
    expect(refreshAll.calls.length).toBeGreaterThan(0);
    expect(window.location.hash).toBe("#/threads/t-9");
  });

  it("asks for an engine first when none is installed", async () => {
    server.workResult = { id: "t-9" };
    await show(detail());
    openMenu();
    choose("Work on this");
    await flush();
    expect(server.calls("POST", "/api/projects/p/pulls/142/work")).toHaveLength(0);
    expect(toasts()).toContain("Install an engine first.");
  });

  it("says why a thread could not start", async () => {
    useWorkspace.setState({ engines: { status: "ready", data: [{ id: "claude", name: "Claude Code", installed: true }], error: null } } as never);
    server.fail("POST", "/api/projects/p/pulls/142/work", 409, "busy", "Engine is busy.");
    await show(detail());
    openMenu();
    choose("Work on this");
    await flush();
    expect(toasts()).toContain("Couldn't start a thread. Engine is busy.");
  });

  it("checks the branch out here, in a worktree, and reports a warning or a failure", async () => {
    server.checkoutResult = { branch: "fix/login", warning: null } as never;
    await show(detail());
    openMenu();
    choose("Check out here");
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/checkout")?.body).toEqual({ worktree: false });
    expect(toasts()).toContain("Checked out fix/login");

    server.checkoutResult = { branch: "fix/login", warning: "Local changes were kept." } as never;
    openMenu();
    choose("Check out in a worktree");
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/checkout")?.body).toEqual({ worktree: true });
    expect(toasts()).toContain("Local changes were kept.");

    server.fail("POST", "/api/projects/p/pulls/142/checkout", 409, "dirty", "Working tree is dirty.");
    openMenu();
    choose("Check out here");
    await flush();
    expect(toasts()).toContain("Couldn't check it out. Working tree is dirty.");
  });
});

describe("the base branch field", () => {
  const field = () => screen.getByRole("textbox", { name: "Base branch" });
  const begin = async () => {
    await show(detail({}, { can_change_base: true } as never));
    openMenu();
    choose("Change base branch");
  };

  it("saves a new base on Enter", async () => {
    await begin();
    fireEvent.change(field(), { target: { value: " develop " } });
    field().focus();
    fireEvent.keyDown(field(), { key: "Enter" });
    await flush();
    expect(server.lastCall("PATCH", "/api/projects/p/pulls/142")?.body).toEqual({ base: "develop" });
    expect(toasts()).toContain("Base branch changed");
  });

  it("sends nothing when the base is unchanged or empty", async () => {
    await begin();
    fireEvent.blur(field());
    await flush();
    expect(server.calls("PATCH", "/api/projects/p/pulls/142")).toHaveLength(0);
    openMenu();
    choose("Change base branch");
    fireEvent.change(field(), { target: { value: "  " } });
    fireEvent.blur(field());
    await flush();
    expect(server.calls("PATCH", "/api/projects/p/pulls/142")).toHaveLength(0);
  });

  it("drops the field on Escape", async () => {
    await begin();
    fireEvent.keyDown(field(), { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "Base branch" })).toBeNull();
  });
});

describe("the page's own states", () => {
  it("pr-detail-signedout: offers sign-in when the first read failed and nobody is signed in", async () => {
    server.forges = [signedOutForge()];
    server.fail("GET", "/api/projects/p/pulls/142", 401, "unauthorized", "Not signed in.");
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
    server.forges = [signedOutForge()];
    server.fail("GET", "/api/projects/p/pulls/142", 401, "unauthorized", "Not signed in.");
    vi.spyOn(window.history, "length", "get").mockReturnValue(1);
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(window.location.hash).toBe("#/pulls");
  });

  it("goes back in history on Not now when there is some", async () => {
    server.forges = [signedOutForge()];
    server.fail("GET", "/api/projects/p/pulls/142", 401, "unauthorized", "Not signed in.");
    vi.spyOn(window.history, "length", "get").mockReturnValue(4);
    const back = vi.spyOn(window.history, "back").mockImplementation(() => undefined);
    render(<PullDetail layout="page" projectId="p" number={142} />);
    await flush();
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(back).toHaveBeenCalled();
  });

  it("opens the merge dialog from the page, and merging sends the merge and says so", async () => {
    server.setPreference("remove_agent_credits_on_merge", false);
    await show(detail({ review_state: "approved" }));
    fireEvent.click(screen.getByRole("button", { name: /^Merge$/ }));
    await flush();
    const dialog = screen.getByRole("dialog", { hidden: true });
    fireEvent.click(within(dialog).getByRole("button", { name: /^Merge|Confirm merge|Squash and merge/ }));
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/merge")?.body).toEqual(
      expect.objectContaining({ expected_head: "abc" }),
    );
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
    expect(within(article).getByRole("link", { name: "Open on GitHub" })).toHaveAttribute("href", "https://github.com/o/r/pull/142");
  });

  it("closes itself with the X, and offers no X without a handler", async () => {
    const onClose = makeRecorder();
    await show(detail(), "panel", { onClose });
    fireEvent.click(screen.getByRole("button", { name: "Close pull request" }));
    expect(onClose.calls).toHaveLength(1);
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
    expect(server.lastCall("PATCH", "/api/projects/p/pulls/142")?.body).toEqual({ title: "Shorter" });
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
    server.setPreference("remove_agent_credits_on_merge", false);
    await show(detail(), "panel");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    const dialog = screen.getByRole("dialog", { hidden: true });
    expect(within(dialog).getByText("Close #142 without merging?")).toBeInTheDocument();
    expect(within(dialog).getByText(`“${server.detail.pull.title}” can be reopened later.`)).toBeInTheDocument();
    await flush(); fireEvent.click(within(dialog).getByRole("button", { name: "Close pull request" }));
    await flush();
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/action")?.body).toEqual({ action: "close" });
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
    expect(server.lastCall("POST", "/api/projects/p/pulls/142/action")?.body).toEqual({ action: "reopen" });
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
    server.hang("GET", "/api/projects/p/pulls/142", { once: true });
    render(<PullDetail layout="panel" projectId="p" number={142} />);
    expect(screen.getByRole("status")).toHaveTextContent("Loading pull request");
    cleanup();
    server.fail("GET", "/api/projects/p/pulls/142", 502, "bad_gateway", "no");
    render(<PullDetail layout="panel" projectId="p" number={142} />);
    await flush();
    expect(screen.getByText("Couldn't load this pull request")).toBeInTheDocument();
    const before = server.calls("GET", "/api/projects/p/pulls/142").length;
    fireEvent.click(screen.getByRole("button", { name: /Try again|Retry/ }));
    await flush();
    expect(server.calls("GET", "/api/projects/p/pulls/142").length).toBeGreaterThan(before);
  });
});

it("withholds a previous Forgejo merge decision while dependencies refresh", async () => {
  const stop = startDataRefresh();
  try {
    const host = { ...detail({ url: "https://code.example.org/o/r/pulls/142" }), forge: "forgejo", capabilities: ["merge"] };
    const merge = () => screen.getByRole("button", { name: "Merge" });
    await show(host);
    expect(merge()).toBeEnabled();
    const pending = server.defer("GET", "/api/projects/p/pulls/142", { once: true });
    act(() => dataChanged("pull:p:142"));
    await act(async () => void (await vi.advanceTimersByTimeAsync(COALESCE_MS)));
    expect(merge()).toBeDisabled();
    expect(screen.getByText("Checking dependencies…")).toBeVisible();
    await act(async () => pending.fail(503, "unavailable", "Timeout"));
    expect(merge()).toBeDisabled();
    expect(screen.getByText(/Couldn’t verify dependencies/)).toBeVisible();
  } finally {
    stop();
  }
});

it("keeps the warm summary formatted but mounts no actions or media before validation", async () => {
  const cached = { ...detail(), body: "## Summary\n\n**Ready** [docs](https://example.com) ![photo](image.png) `src/app.ts`\n\n> - [nested](https://example.com/nested) ![nested image](nested.png)\n\n- [x] Done\n\n```js\nhello\n```" };
  await show(cached);
  cleanup();
  const pending = server.defer("GET", "/api/projects/p/pulls/142", { once: true });
  const { container } = render(<PullDetail layout="page" projectId="p" number={142} />);
  await flush();
  expect(screen.getByText("Checking for updates…")).toBeVisible();
  const summary = container.querySelector(".pull-cols .pull-main .pull-summary .md");
  expect(summary?.querySelector("h3")).toHaveTextContent("Summary");
  expect(container.querySelector(".pull-summary-header b")).toBeNull();
  expect(summary?.querySelector("blockquote li")).toHaveTextContent("nested nested image");
  expect(summary?.querySelector("strong")).toHaveTextContent("Ready");
  expect(summary).toHaveTextContent("docs photo");
  expect(summary?.querySelector("a, img, button, video, iframe, input")).toBeNull();
  expect(container.querySelector(".pull-side button, .pull-forge")).toBeNull();
  expect(screen.getByRole("tab", { name: "Summary" })).toBeDisabled();
  await act(async () => pending.fail(503, "unavailable", "Timeout"));
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t refresh this review.");
  expect(container.querySelector(".pull-summary .md a, .pull-summary .md img, .pull-summary .md button")).toBeNull();
  const retry = server.defer("GET", "/api/projects/p/pulls/142", { once: true });
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  await flush();
  expect(screen.getByText("Checking for updates…")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  await act(async () => retry.resolveJson({ ...cached, body: "Verified description" }));
  await flush();
  expect(screen.getByText("Verified description")).toBeVisible();
  expect(screen.getByRole("button", { name: "Edit description" })).toBeEnabled();
});

it.each(["extras", "viewer", "detail"] as const)("reserves the warm review banner when %s arrives first", async (first) => {
  const pull = detail({}, { reviewers: ["me"] });
  server.details = { details: [{ project_id: "p", number: 142, comment_count: 2, requested_reviewers: [{ name: "me", kind: "user" }] }], paused: [] };
  await show(pull);
  expect(screen.getByText("Your review is requested")).toBeVisible();
  cleanup();
  const reads = {
    detail: server.defer("GET", "/api/projects/p/pulls/142"),
    viewer: server.defer("GET", "/api/forges"),
    extras: server.defer("POST", "/api/pulls/details"),
  };
  const answers = { detail: pull, viewer: server.forges, extras: server.details };
  await show(pull);
  const waiting = () => {
    expect(screen.getByRole("tab", { name: "Conversation · 2" })).toBeVisible();
    const banner = document.querySelector(".pulls-banner");
    expect(banner).toHaveTextContent("Checking for updates…");
    expect(banner?.querySelector("button")).toBeNull();
    expect(screen.queryByText("Your review is requested")).toBeNull();
  };
  waiting();
  const last = first === "extras" ? "viewer" : "extras";
  for (const key of [first, first === "detail" ? "viewer" : "detail", last] as const) {
    await act(async () => reads[key].resolveJson(answers[key]));
    await flush();
    if (key !== last) waiting();
    if (first === "extras" && key === "detail") expect(screen.getByText("Requested from @me")).not.toBeVisible();
  }
  expect(screen.getByText("Your review is requested")).toBeVisible();
  expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
  expect(screen.getByText("Requested from you")).toBeVisible();
});

it.each(["negative", "failed", "ordinary", "another reviewer", "offline"] as const)("releases the review slot for a %s reviewer read", async (result) => {
  const reviewers = result === "ordinary" ? [] : [result === "another reviewer" ? "sam" : "me"];
  const pull = detail({}, { reviewers });
  server.details = { details: [{ project_id: "p", number: 142, requested_reviewers: reviewers.map((name) => ({ name, kind: "user" })) }], paused: [] };
  await show(pull);
  cleanup();
  const extras = server.defer("POST", "/api/pulls/details");
  await show(pull);
  if (result === "offline") {
    act(() => useConnection.setState({ offline: true }));
    expect(document.querySelectorAll(".pulls-banner")).toHaveLength(1);
    expect(screen.getByText(/You’re offline/)).toBeVisible();
    expect(screen.queryByText("Checking for updates…")).toBeNull();
    act(() => useConnection.setState({ offline: false }));
  }
  expect(document.querySelector(".pulls-banner") !== null).toBe(result !== "ordinary" && result !== "another reviewer");
  await act(async () => result === "failed" ? extras.fail(503, "failed", "Timeout") : extras.resolveJson({ details: [], paused: [] }));
  await flush();
  expect(document.querySelector(".pulls-banner")).toBeNull();
  expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
});

it.each(["resolved", "failed"])("does not reserve someone else's review while the viewer reloads (%s)", async (result) => {
  const pull = detail({}, { reviewers: ["sam"] });
  server.details = { details: [{ project_id: "p", number: 142, requested_reviewers: [{ name: "sam", kind: "user" }] }], paused: [] };
  await show(pull);
  cleanup();
  const fresh = server.defer("GET", "/api/projects/p/pulls/142");
  const extras = server.defer("POST", "/api/pulls/details");
  const viewer = server.defer("GET", "/api/forges");
  await show(pull);
  expect(document.querySelector(".pulls-banner")).toBeNull();
  await act(async () => fresh.resolveJson(pull));
  expect(document.querySelector(".pulls-banner")).toBeNull();
  await act(async () => extras.resolveJson(server.details));
  expect(document.querySelector(".pulls-banner")).toBeNull();
  expect(screen.getByText("Requested from @sam")).not.toBeVisible();
  expect(screen.getByRole("status", { name: "Loading reviewers" })).toHaveAttribute("aria-busy", "true");
  expect(screen.queryByText("Loading reviewers…")).toBeNull();
  await act(async () => void (await vi.advanceTimersByTimeAsync(MOTION.wait)));
  expect(screen.getByText("Loading reviewers…")).toBeVisible();
  await act(async () => result === "failed" ? viewer.fail(503, "failed", "Timeout") : viewer.resolveJson(server.forges));
  expect(screen.getByText("Requested from @sam")).toBeVisible();
  expect(screen.queryByRole("status", { name: "Loading reviewers" })).toBeNull();
  expect(document.querySelector(".pulls-banner")).toBeNull();
});

it.each(["held", "settled"])("drops %s review data when the head changes with the same timestamp", async (previous) => {
  const pull = detail({}, { reviewers: ["me"] });
  server.details = { details: [{ project_id: "p", number: 142, comment_count: 7, requested_reviewers: [{ name: "me", kind: "user" }] }], paused: [] };
  await show(pull);
  cleanup();
  const fresh = server.defer("GET", "/api/projects/p/pulls/142");
  const old = previous === "held" ? server.defer("POST", "/api/pulls/details", { once: true }) : null;
  await show(pull);
  const extras = server.defer("POST", "/api/pulls/details", { once: true });
  server.detail = { ...pull, head_sha: "changed", reviewers: [] };
  await act(async () => fresh.resolveJson(server.detail));
  await flush();
  expect(screen.queryByText("Your review is requested")).toBeNull();
  expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
  expect(screen.getByRole("tab", { name: "Conversation" })).toBeVisible();
  expect(server.lastCall("POST", "/api/pulls/details")?.body).toMatchObject({ fresh: true });
  await act(async () => old?.resolveJson(server.details));
  expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
  await act(async () => extras.fail(503, "failed", "Timeout"));
  const stop = startDataRefresh();
  try {
    const count = server.calls("POST", "/api/pulls/details").length;
    server.details = { details: [], paused: [] };
    act(() => dataChanged("pull:p:142"));
    await act(async () => void (await vi.advanceTimersByTimeAsync(COALESCE_MS)));
    expect(server.calls("POST", "/api/pulls/details")).toHaveLength(count + 1);
    expect(server.lastCall("POST", "/api/pulls/details")?.body).toMatchObject({ fresh: true });
    expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
  } finally {
    stop();
  }
});
