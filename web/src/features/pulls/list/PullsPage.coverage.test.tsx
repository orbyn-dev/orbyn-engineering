import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pullsApi } from "../../../api/pulls";
import { ApiFailure } from "../../../api/client";
import type { PullList, PullListEntry } from "../../../api/types";
import { forgetKept } from "../../../lib/keptData";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { setViewportWidth } from "../../../test-support";
import { useProjectRepoPulls } from "./useProjectRepoPulls";
import { PullsPage } from "./PullsPage";

const entry = (number: number, over: Record<string, unknown> = {}): PullListEntry =>
  ({
    project_id: "p",
    project_name: "p",
    pull: {
      number,
      title: `Pull ${number}`,
      url: `https://github.com/o/r/pull/${number}`,
      state: "open",
      draft: false,
      labels: [],
      head: `feat/${number}`,
      author: "riley",
      review_state: null,
      checks_state: null,
      ...over,
    },
  }) as unknown as PullListEntry;

const listOf = (...pulls: PullListEntry[]): PullList => ({ pulls, failed: [] });

const signedIn = { id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: true, enabled: true, accounts: ["me"], viewer: "me", problem: null };

const toasts = () => useUi.getState().toasts.map((toast) => toast.text);

const settle = () =>
  act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });

beforeEach(() => {
  forgetKept();
  window.location.hash = "#/pulls";
  useUi.setState({ toasts: [] });
  useWorkspace.setState({ projects: { status: "ready", data: [{ id: "p", name: "Alpha", path: "/a" }], error: null } } as never);
  vi.spyOn(pullsApi, "list").mockResolvedValue(listOf());
  vi.spyOn(pullsApi, "forges").mockResolvedValue([signedIn]);
  vi.spyOn(pullsApi, "details").mockResolvedValue({ details: [], paused: [] });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  window.location.hash = "";
});

describe("the list's states", () => {
  it("pr-list-none: says there is nothing yet when the service lists no pull requests", async () => {
    render(<PullsPage initialView="table" />);
    expect(await screen.findByText("No pull requests yet.")).toBeInTheDocument();
  });

  it("says it could not load, and Try again reads the list again", async () => {
    const list = vi.mocked(pullsApi.list);
    list.mockRejectedValue(new ApiFailure("bad_gateway", "The service is down.", 502));
    render(<PullsPage initialView="table" />);
    expect(await screen.findByText("Couldn't load pull requests")).toBeInTheDocument();
    list.mockResolvedValue(listOf(entry(1)));
    fireEvent.click(screen.getByRole("button", { name: /Try again|Retry/ }));
    expect(await screen.findByText("Pull 1")).toBeInTheDocument();
  });

  it("pr-list-error: says the forge cannot be reached, and Copy details puts each project's message on the clipboard", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue({ pulls: [], failed: [{ project_id: "p", message: "no route to host" }] } as never);
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    render(<PullsPage initialView="table" />);
    expect(await screen.findByText("Can’t reach GitHub")).toBeInTheDocument();
    expect(screen.getByText("GitHub didn’t respond.")).toBeInTheDocument();
    // The counts have nothing to say while the list cannot be read: an en dash, never 0.
    expect(screen.getByRole("button", { name: "Open · \u2013" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Drafts · \u2013" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Copy details/ }));
    await settle();
    expect(writeText).toHaveBeenCalledWith("Alpha: no route to host");
    expect(toasts()).toContain("Copied");
    const reads = vi.mocked(pullsApi.list).mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: /Retry/ }));
    await settle();
    expect(vi.mocked(pullsApi.list).mock.calls.length).toBeGreaterThan(reads);
  });

  it("says copying failed when the clipboard refuses", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue({ pulls: [], failed: [{ project_id: "p", message: "down" }] } as never);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText: () => Promise.reject(new Error("denied")) } });
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: /Copy details/ }));
    await settle();
    expect(toasts()).toContain("Couldn't copy");
  });

  it("pr-list-signedout: offers sign-in when the forge is installed but nobody is signed in, and Sign in opens the source control settings", async () => {
    vi.mocked(pullsApi.forges).mockResolvedValue([{ ...signedIn, signed_in: false, viewer: undefined }]);
    render(<PullsPage initialView="table" />);
    expect(await screen.findByRole("heading", { name: "Sign in to GitHub" })).toBeInTheDocument();
    expect(screen.getByText("Sign in to GitHub to view pull requests and reviews.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Not now" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Refresh" })).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign in to GitHub" }));
    expect(window.location.hash).toContain("source-control");
  });

  it("goes home on Not now when there is no history to go back to", async () => {
    vi.mocked(pullsApi.forges).mockResolvedValue([{ ...signedIn, signed_in: false, viewer: undefined }]);
    vi.spyOn(window.history, "length", "get").mockReturnValue(1);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    expect(window.location.hash).toBe("#/");
  });

  it("goes back on Not now when there is history", async () => {
    vi.mocked(pullsApi.forges).mockResolvedValue([{ ...signedIn, signed_in: false, viewer: undefined }]);
    vi.spyOn(window.history, "length", "get").mockReturnValue(3);
    const back = vi.spyOn(window.history, "back").mockImplementation(() => undefined);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    expect(back).toHaveBeenCalled();
  });

  it("pr-list-offline: says it is offline with the age of what is shown, and Retry reads again", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    await act(async () => useConnection.setState({ offline: true }));
    expect(screen.getByText(/You’re offline\. Showing what was loaded/)).toBeInTheDocument();
    const reads = vi.mocked(pullsApi.list).mock.calls.length;
    fireEvent.click(within(screen.getByText(/You’re offline/).closest(".pulls-banner") as HTMLElement).getByRole("button", { name: "Retry" }));
    await settle();
    expect(vi.mocked(pullsApi.list).mock.calls.length).toBeGreaterThan(reads);
  });

  it("offers no Merge on a row that is ready while offline", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1, { review_state: "approved", checks_state: "pass" })));
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 1, mergeable: "mergeable" }], paused: [] } as never);
    useConnection.setState({ offline: true });
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    await settle();
    expect(screen.queryByRole("button", { name: "Merge #1" })).toBeNull();
    expect(screen.getByRole("button", { name: "Close #1" })).toBeInTheDocument();
  });
});

describe("searching and filtering", () => {
  it("pr-list-filtered: says nothing matches a search, and Clear filters brings every row back", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    vi.mocked(pullsApi.list).mockResolvedValue(listOf());
    const field = screen.getByRole("textbox", { name: "Search pull requests" });
    fireEvent.change(field, { target: { value: "zzz" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(await screen.findByText("No pull requests match")).toBeInTheDocument();
    expect(screen.getByText('Nothing in Open matches "zzz".')).toBeInTheDocument();
    expect(vi.mocked(pullsApi.list).mock.calls.some((call) => call[1] === "zzz")).toBe(true);
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByText("Pull 1")).toBeInTheDocument();
    expect(field).toHaveValue("");
  });

  it("names a label word in the empty answer", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    const field = screen.getByRole("textbox", { name: "Search pull requests" });
    fireEvent.change(field, { target: { value: "label:bug " } });
    expect(await screen.findByText("No pull requests match")).toBeInTheDocument();
    expect(screen.getByText("Nothing in Open matches label:bug.")).toBeInTheDocument();
  });

  it("asks the service for closed pull requests when the Closed pill is chosen", async () => {
    render(<PullsPage initialView="table" />);
    await screen.findByText("No pull requests yet.");
    fireEvent.click(screen.getByRole("button", { name: "Closed" }));
    await settle();
    expect(vi.mocked(pullsApi.list).mock.calls.some((call) => call[0] === "closed")).toBe(true);
  });

  it("narrows the rows to drafts from the Drafts pill and counts them", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1), entry(2, { draft: true })));
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    expect(screen.getByRole("button", { name: "Drafts · 1" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Drafts · 1" }));
    expect(screen.queryByText("Pull 1")).toBeNull();
    expect(screen.getByText("Pull 2")).toBeInTheDocument();
  });
});

describe("what a row does", () => {
  it("reopens a closed pull request, says so, and reads the list again", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(5, { state: "closed" })));
    const action = vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: "Reopen #5" }));
    await settle();
    expect(action).toHaveBeenCalledWith("p", 5, "reopen");
    expect(toasts()).toContain("Reopened");
  });

  it("says why a reopen failed", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(5, { state: "closed" })));
    vi.spyOn(pullsApi, "action").mockRejectedValue(new ApiFailure("conflict", "Branch was deleted.", 409));
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: "Reopen #5" }));
    await settle();
    expect(toasts()).toContain("Couldn't do that. Branch was deleted.");
  });

  it("marks a draft ready for review", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(6, { draft: true })));
    const update = vi.spyOn(pullsApi, "update").mockResolvedValue(undefined);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: "Ready for review #6" }));
    await settle();
    expect(update).toHaveBeenCalledWith("p", 6, { draft: false });
    expect(toasts()).toContain("Ready for review");
  });

  it("asks before closing, names the title, and closes only on the confirmation", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(7)));
    const action = vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: "Close #7" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Close #7 without merging?")).toBeInTheDocument();
    expect(within(dialog).getByText("“Pull 7” can be reopened later.")).toBeInTheDocument();
    expect(action).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Close pull request" }));
    await settle();
    expect(action).toHaveBeenCalledWith("p", 7, "close");
    expect(toasts()).toContain("Closed");
  });

  it("leaves the pull request open when the confirmation is cancelled", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(7)));
    const action = vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: "Close #7" }));
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(action).not.toHaveBeenCalled();
  });

  it("opens the merge dialog from a row that is ready to merge, and Cancel closes it", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(8, { review_state: "approved", checks_state: "pass" })));
    vi.mocked(pullsApi.details).mockResolvedValue({ details: [{ project_id: "p", number: 8, mergeable: "mergeable" }], paused: [] } as never);
    vi.spyOn(pullsApi, "detail").mockReturnValue(new Promise(() => {}));
    vi.spyOn(pullsApi, "mergeMethodSetting").mockResolvedValue(null);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("button", { name: "Merge #8" }));
    const dialog = await screen.findByRole("dialog");
    expect(pullsApi.detail).toHaveBeenCalledWith("p", 8, expect.anything());
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("opens the pull request page from the title, from a click on the row, and reads the list again on the way back", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(9)));
    vi.spyOn(pullsApi, "detail").mockReturnValue(new Promise(() => {}));
    render(<PullsPage initialView="table" />);
    fireEvent.click((await screen.findByText("Pull 9")).closest("li") as HTMLElement);
    expect(window.location.hash).toBe("#/pulls/p/9");
    expect(await screen.findByRole("article", { name: "Pull request #9" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Pull requests" })).toBeNull();
    const reads = vi.mocked(pullsApi.list).mock.calls.length;
    await act(async () => void (window.location.hash = "#/pulls"));
    expect(await screen.findByText("Pull 9")).toBeInTheDocument();
    await waitFor(() => expect(vi.mocked(pullsApi.list).mock.calls.length).toBeGreaterThan(reads));
  });

  it("ignores a click on a control inside the row", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(9, { state: "closed" })));
    vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select #9" }));
    expect(window.location.hash).toBe("#/pulls");
  });
});

describe("closing several at once", () => {
  const two = () => vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1), entry(2), entry(3)));

  it("counts the picked rows, and Clear drops the selection", async () => {
    two();
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select #1" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Select #2" }));
    expect(screen.getByText("2 selected")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("checkbox", { name: "Select #2" }));
    expect(screen.getByText("1 selected")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    expect(screen.queryByText(/selected/)).toBeNull();
  });

  it("sends one request per project and says how many were closed", async () => {
    two();
    const closeMany = vi.spyOn(pullsApi, "closeMany").mockResolvedValue([{ number: 1, ok: true }, { number: 3, ok: true }] as never);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select #1" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Select #3" }));
    fireEvent.click(screen.getByRole("button", { name: "Close selected" }));
    await settle();
    expect(closeMany).toHaveBeenCalledTimes(1);
    expect(closeMany).toHaveBeenCalledWith("p", [1, 3]);
    expect(toasts()).toContain("Closed 2");
    expect(screen.queryByText(/selected/)).toBeNull();
  });

  it("blocks a duplicate Close and keeps a newer selection when the first close finishes", async () => {
    two();
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    const close = vi.spyOn(pullsApi, "closeMany").mockImplementation(async () => {
      await held;
      return [{ number: 1, ok: true, message: null }];
    });
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select #1" }));
    const button = screen.getByRole("button", { name: "Close selected" });
    fireEvent.click(button);
    fireEvent.click(button);
    fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Select #3" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Select #1" }));
    expect(screen.getByRole("button", { name: "Close selected" })).toBeDisabled();
    await act(async () => release());
    expect(screen.getByRole("checkbox", { name: "Select #1" })).toBeChecked();
    expect(close).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("checkbox", { name: "Select #3" })).toBeChecked();
    expect(close).toHaveBeenCalledWith("p", [1]);
    expect(screen.getByRole("button", { name: "Close selected" })).toBeEnabled();
  });

  it("names the pull requests the service could not close", async () => {
    two();
    vi.spyOn(pullsApi, "closeMany").mockResolvedValue([{ number: 1, ok: true }, { number: 2, ok: false }] as never);
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select #1" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Select #2" }));
    fireEvent.click(screen.getByRole("button", { name: "Close selected" }));
    await settle();
    expect(toasts()).toContain("Couldn't close #2");
    expect(screen.getByRole("checkbox", { name: "Select #1" })).not.toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Select #2" })).toBeChecked();
    vi.mocked(pullsApi.closeMany).mockResolvedValueOnce([{ number: 2, ok: true, message: null }]);
    fireEvent.click(screen.getByRole("button", { name: "Close selected" }));
    await settle();
    expect(pullsApi.closeMany).toHaveBeenLastCalledWith("p", [2]);
    expect(screen.queryByRole("button", { name: "Close selected" })).toBeNull();
  });

  it("keeps the selection and says so when the request itself fails", async () => {
    two();
    vi.spyOn(pullsApi, "closeMany").mockRejectedValue(new ApiFailure("bad_gateway", "No answer.", 502));
    render(<PullsPage initialView="table" />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select #1" }));
    fireEvent.click(screen.getByRole("button", { name: "Close selected" }));
    await settle();
    expect(toasts()).toContain("Couldn't close those. No answer.");
    expect(screen.getByText("1 selected")).toBeInTheDocument();
  });
});

describe("the details the list asks for", () => {
  it("says the details are unavailable on a failed read, and Retry asks again", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    vi.mocked(pullsApi.details).mockRejectedValue(new ApiFailure("bad_gateway", "no", 502));
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    const retry = await screen.findByRole("button", { name: "Retry loading details" });
    const reads = vi.mocked(pullsApi.details).mock.calls.length;
    fireEvent.click(retry);
    await settle();
    expect(vi.mocked(pullsApi.details).mock.calls.length).toBeGreaterThan(reads);
  });

  it("puts the details notice under the toolbar on a phone", async () => {
    setViewportWidth(500);
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    vi.mocked(pullsApi.details).mockRejectedValue(new ApiFailure("bad_gateway", "no", 502));
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    const retry = await screen.findByRole("button", { name: "Retry loading details" });
    expect(retry.closest("p")).toHaveClass("pulls-upd-phone");
    expect(screen.queryByRole("status")).toBeNull();
    fireEvent.click(retry);
    await settle();
  });

  it("shows the Crew run marker only for the row the run link names", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(142), entry(143)));
    const fetch = vi.fn((input: unknown) =>
      Promise.resolve(
        String(input).includes("number=142")
          ? new Response(JSON.stringify({ task: "t" }), { status: 200 })
          : new Response(JSON.stringify({ code: "not_found", message: "none" }), { status: 404 }),
      ),
    );
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 142");
    await waitFor(() => expect(screen.getAllByText("Crew run")).toHaveLength(1));
  });
});

describe("the refresh button", () => {
  it.each(["success", "failure"])("keeps an unrelated repository’s delayed %s when refreshing the selected list", async outcome => {
    const repos = ["p", "b"].map(id => ({
      id, name: id, path: "/" + id, primary: id === "p", trusted: true, is_git: true,
      has_remote: true, branch: "main", branches: ["main"], clone: null,
    }));
    let releaseB!: () => void;
    let releaseOldA!: () => void;
    const heldB = new Promise<void>(resolve => { releaseB = resolve; });
    const oldA = new Promise<void>(resolve => { releaseOldA = resolve; });
    const read = vi.spyOn(pullsApi, "projectPulls")
      .mockResolvedValueOnce([entry(1).pull])
      .mockImplementationOnce(async () => {
        await heldB;
        if (outcome === "failure") throw new ApiFailure("bad_gateway", "Repository B offline", 502);
        return [entry(2).pull];
      })
      .mockImplementationOnce(async () => { await oldA; return [entry(3).pull]; })
      .mockResolvedValueOnce([entry(4).pull]);
    const { result, rerender } = renderHook((selectedRepoId: string | null) =>
      useProjectRepoPulls({ projectId: "p", repos, states: ["open"], query: "", selectedRepoId }),
    { initialProps: null as string | null });
    await settle();
    expect(result.current.pulls.map(row => row.pull.number)).toEqual([1]);
    expect(result.current.loadingRepos).toBe(1);
    rerender("p");
    act(() => result.current.reload());
    await act(async () => result.current.reloadNow());
    await act(async () => { releaseOldA(); releaseB(); });
    expect(result.current.pulls.map(row => row.pull.number)).toEqual([4]);
    rerender("b");
    expect(result.current.loading).toBe(false);
    if (outcome === "failure") expect(result.current.repoErrors.b).toBe("Repository B offline");
    else expect(result.current.pulls.map(row => row.pull.number)).toEqual([2]);
    expect(read.mock.calls.map(call => call[3])).toEqual([undefined, "b", undefined, undefined]);
  });

  it("reads again when Refresh is pressed on the phone layout too", async () => {
    setViewportWidth(500);
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    const reads = vi.mocked(pullsApi.list).mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
    await settle();
    expect(vi.mocked(pullsApi.list).mock.calls.length).toBeGreaterThan(reads);
  });

  it("says Updated once the list is read", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    render(<PullsPage initialView="table" />);
    await screen.findByText("Pull 1");
    expect(screen.getByRole("status")).toHaveTextContent(/^Updated/);
  });

  it("shows RateLimitBanner in ReviewWorkspace mode when comment_count is paused and omits it when paused is empty", async () => {
    setViewportWidth(1440);
    vi.mocked(pullsApi.list).mockResolvedValue(listOf(entry(1)));
    vi.spyOn(pullsApi, "detail").mockReturnValue(new Promise(() => {}));
    vi.mocked(pullsApi.details).mockResolvedValue({
      details: [{ project_id: "p", number: 1 } as never],
      paused: ["comment_count"],
      resume_at: new Date(Date.now() + 60_000).toISOString(),
    });
    const first = render(<PullsPage />);
    expect(await screen.findByText(/GitHub is limiting requests, so comment counts are paused\./)).toBeVisible();
    first.unmount();

    forgetKept();
    vi.mocked(pullsApi.details).mockResolvedValue({
      details: [{ project_id: "p", number: 1, comment_count: 3 } as never],
      paused: [],
    });
    render(<PullsPage />);
    await screen.findByRole("option", { name: /Pull 1/ });
    await settle();
    expect(screen.queryByText(/GitHub is limiting requests/)).toBeNull();
  });
});
