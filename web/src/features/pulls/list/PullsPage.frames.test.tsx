import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pullsApi } from "../../../api/pulls";
import type { PullDetailsResponse, PullList, PullListEntry } from "../../../api/types";
import { forgetKept } from "../../../lib/keptData";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { PullsPage } from "./PullsPage";

/** The rows the Engineer Designs list frames draw: four pull requests across three projects. */
const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const entry = (number: number, project: string, over: Record<string, unknown> = {}): PullListEntry =>
  ({
    project_id: project,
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
      checks_state: "pass",
      checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
      updated_at: minutesAgo(4),
      ...over,
    },
  }) as unknown as PullListEntry;

const people = [
  { kind: "user", name: "riley" },
  { kind: "user", name: "sam" },
  { kind: "user", name: "marilyn" },
];

const signedIn = { id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: true, enabled: true, accounts: ["me"], viewer: "me", problem: null };

type Detail = Partial<PullDetailsResponse["details"][number]>;

/** What the details read answers for each number; a number with nothing here answers no fields at all. */
let detailsBy: Record<number, Detail> = {};

beforeEach(() => {
  forgetKept();
  window.location.hash = "#/pulls";
  detailsBy = {};
  useWorkspace.setState({
    projects: {
      status: "ready",
      data: [
        { id: "eng", name: "orbyn-engineering", path: "/e" },
        { id: "plan", name: "orbyn-planner", path: "/p" },
        { id: "engine", name: "orbyn-engine", path: "/n" },
      ],
      error: null,
    },
  } as never);
  vi.spyOn(pullsApi, "forges").mockResolvedValue([signedIn]);
  vi.spyOn(pullsApi, "details").mockImplementation(async (body) => ({
    details: body.pulls.map((one) => ({ project_id: one.project_id, number: Number(one.number), ...(detailsBy[Number(one.number)] ?? {}) })) as PullDetailsResponse["details"],
    paused: [],
  }));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  window.location.hash = "";
});

const listOf = (...pulls: PullListEntry[]): PullList => ({ pulls, failed: [] });
const settle = () => act(async () => void (await new Promise((resolve) => setTimeout(resolve, 0))));
const rowOf = (title: string) => screen.getByText(title).closest("li") as HTMLElement;
const metaLine = (row: HTMLElement) => row.querySelector("small")?.textContent ?? "";
const stateWords = () => [...document.querySelectorAll(".pull-state-word")].map((word) => word.textContent);

/** The open list of the frames: #142 first, then the three rows every frame keeps the same. */
const board = (first: Record<string, unknown> = {}) =>
  listOf(
    entry(142, "eng", { title: "Return to the page people came from", head: "fix/login", ...first }),
    entry(139, "eng", {
      title: "Project icon picker",
      head: "feat/icon-picker",
      author: "mika",
      checks_state: "fail",
      review_state: "changes_requested",
      updated_at: minutesAgo(120),
      checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: [] },
    }),
    entry(3, "plan", { title: "Calendar feed token", head: "feat/calendar", author: "sam", review_state: "approved", updated_at: minutesAgo(60 * 24) }),
    entry(57, "engine", {
      title: "Footer links",
      head: "fix/footer",
      author: "mika",
      draft: true,
      checks_state: null,
      checks: { total: 0, passing: 0, failing: 0, running: 0, failing_names: [] },
      updated_at: minutesAgo(60 * 24 * 3),
    }),
  );

const show = async (list: PullList, title = "Return to the page people came from") => {
  vi.spyOn(pullsApi, "list").mockResolvedValue(list);
  render(<PullsPage />);
  await screen.findByText(title);
  await settle();
};

const headText = () => document.querySelector(".pulls-head")?.textContent ?? "";

describe("the list's row states", () => {
  it("pr-list-running: a row whose checks run says Running · 2 of 4 with a spinner and the 4m age", async () => {
    await show(board({ checks_state: "pending", checks: { total: 4, passing: 0, failing: 0, running: 2, failing_names: [] } }));
    const row = rowOf("Return to the page people came from");
    expect(within(row).getByText("Running · 2 of 4")).toBeInTheDocument();
    expect(row.querySelector(".pull-res[data-tone=running] .pull-spin")).not.toBeNull();
    expect(metaLine(row)).toBe("#142 · fix/login · orbyn-engineering · riley");
    expect(row.querySelector(".pull-age")).toHaveTextContent("4m");
    for (const name of ["Title and state", "Checks", "Reviewers", "Your review", "Updated"]) expect(headText()).toContain(name);
    expect(screen.getByRole("button", { name: "Open · 4" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Drafts · 1" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Search pull requests" })).toHaveAttribute("placeholder", "Search, or label:bug");
    expect(screen.getByRole("button", { name: "All projects" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sort: Updated" })).toBeInTheDocument();
  });

  it("pr-list-failed: a failed check says Failing · and the job, in the failing tone", async () => {
    await show(board({ checks_state: "fail", checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e (macOS)"] } }));
    const mark = within(rowOf("Return to the page people came from")).getByText("Failing · e2e (macOS)");
    expect(mark.closest(".pull-res")).toHaveAttribute("data-tone", "fail");
    // A failure with no job name on the forge's side says only Failing.
    expect((rowOf("Project icon picker").querySelector(".pull-checks-cell .pull-res-word")?.textContent ?? "").replace(/^Checks /, "")).toBe("Failing");
    expect(within(rowOf("Calendar feed token")).getByText("Passing")).toBeInTheDocument();
    expect(within(rowOf("Footer links")).getByText("No checks")).toBeInTheDocument();
  });

  it("pr-list-review: a review asked of the person reads Review requested in the Your review column", async () => {
    // The signed-in login is among the people asked on #142 only.
    detailsBy = {
      142: { requested_reviewers: [{ kind: "user", name: "me" }, ...people.slice(0, 2)] as never, viewer_review_state: "none" },
      139: { requested_reviewers: people as never, viewer_review_state: "none" },
    };
    await show(board());
    await waitFor(() => expect(rowOf("Return to the page people came from").querySelector(".pull-yours-cell")).toHaveTextContent("Review requested"));
    expect(rowOf("Return to the page people came from").querySelector(".pull-mine")).toHaveAttribute("data-tone", "act");
    expect(rowOf("Project icon picker").querySelector(".pull-yours-cell")).not.toHaveTextContent("Review requested");
    expect(within(rowOf("Return to the page people came from")).getByText("+1")).toBeInTheDocument();
  });

  it("pr-list-changes: changes requested read Changes after the reviewers, on every row that has them", async () => {
    detailsBy = { 142: { requested_reviewers: people as never }, 139: { requested_reviewers: people as never } };
    await show(board({ author: "mika", review_state: "changes_requested" }));
    await waitFor(() => expect(rowOf("Return to the page people came from").querySelector(".pull-rword")).toHaveTextContent("Changes"));
    expect(rowOf("Project icon picker").querySelector(".pull-rword")).toHaveTextContent("Changes");
    expect(metaLine(rowOf("Return to the page people came from"))).toBe("#142 · fix/login · orbyn-engineering · mika");
    // On someone else's pull request the word stays ink.
    expect(rowOf("Return to the page people came from").querySelector(".pull-rword")).toHaveAttribute("data-tone", "quiet");
  });

  it("pr-list-approved: an approved row whose checks pass says Ready to merge, offers Merge and reads Approved", async () => {
    detailsBy = { 142: { requested_reviewers: people as never, mergeable: "mergeable" } };
    await show(board({ review_state: "approved" }));
    await waitFor(() => expect(stateWords()).toContain("Ready to merge"));
    const row = rowOf("Return to the page people came from");
    expect(within(row).getByText("Ready to merge")).toHaveClass("pull-state-word");
    expect(row.querySelector(".pull-rword")).toHaveTextContent("Approved");
    expect(within(row).getByRole("button", { name: "Merge #142" })).toHaveTextContent("Merge");
    expect(within(row).getByRole("button", { name: "Close #142" })).toBeInTheDocument();
  });

  it("pr-list-conflict: a known conflict is the state word and wins over Ready to merge, with no Merge", async () => {
    detailsBy = { 142: { requested_reviewers: people as never, mergeable: "conflicting" } };
    await show(board({ review_state: "approved" }));
    await waitFor(() => expect(stateWords()).toContain("Conflicts"));
    expect(within(rowOf("Return to the page people came from")).getByText("Conflicts")).toHaveClass("pull-state-word");
    expect(within(rowOf("Return to the page people came from")).queryByText("Ready to merge")).toBeNull();
    expect(screen.queryByRole("button", { name: "Merge #142" })).toBeNull();
    expect(within(rowOf("Return to the page people came from")).getByRole("button", { name: "Close #142" })).toBeInTheDocument();
  });

  it("pr-list-draft: a draft says Draft after its title, offers Ready for review, and counts in the Drafts pill", async () => {
    await show(board({ draft: true, checks_state: null, checks: { total: 0, passing: 0, failing: 0, running: 0, failing_names: [] } }));
    const row = rowOf("Footer links");
    expect(within(row).getByText("Draft")).toHaveClass("pull-state-word");
    expect(within(row).getByText("No checks")).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "Ready for review #57" })).toBeInTheDocument();
    expect(row.querySelector(".pull-row-name")).toHaveAttribute("data-quiet", "true");
    expect(within(rowOf("Return to the page people came from")).getByText("No checks")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Drafts · 2" })).toBeInTheDocument();
  });

  it("pr-list-merged: the Merged pill asks for merged pull requests, and a row says Merged with no Close", async () => {
    const merged = (n: number, title: string) => entry(n, "eng", { title, state: "merged", head: `feat/${n}`, review_state: "approved" });
    vi.spyOn(pullsApi, "list").mockImplementation(async (state) => (state === "merged" ? listOf(merged(142, "Return to the page people came from"), merged(138, "Usage cost filters"), merged(137, "Settings scoped rows")) : board()));
    render(<PullsPage />);
    await screen.findByText("Project icon picker");
    fireEvent.click(screen.getByRole("button", { name: "Merged" }));
    await screen.findByText("Usage cost filters");
    expect(vi.mocked(pullsApi.list).mock.calls.some((call) => call[0] === "merged")).toBe(true);
    expect(stateWords()).toEqual(["Merged", "Merged", "Merged"]);
    const row = rowOf("Usage cost filters");
    expect(metaLine(row)).toBe("#138 · feat/138 · orbyn-engineering · riley");
    expect(row.querySelector(".pull-row-name")).toHaveAttribute("data-quiet", "true");
    expect(within(row).queryByRole("button", { name: /^Close #/ })).toBeNull();
    expect(within(row).queryByRole("button", { name: /^Merge #/ })).toBeNull();
  });

  it("pr-list-closed: the Closed pill asks for closed pull requests, and a row says Closed with Reopen", async () => {
    const closed = (n: number, title: string) => entry(n, "eng", { title, state: "closed", head: `chore/${n}`, author: "sam", checks: { total: 0, passing: 0, failing: 0, running: 0, failing_names: [] }, checks_state: null });
    vi.spyOn(pullsApi, "list").mockImplementation(async (state) => (state === "closed" ? listOf(closed(131, "Rename workspace")) : board()));
    render(<PullsPage />);
    await screen.findByText("Project icon picker");
    fireEvent.click(screen.getByRole("button", { name: "Closed" }));
    await screen.findByText("Rename workspace");
    expect(vi.mocked(pullsApi.list).mock.calls.some((call) => call[0] === "closed")).toBe(true);
    const row = rowOf("Rename workspace");
    expect(within(row).getByText("Closed")).toHaveClass("pull-state-word");
    expect(within(row).getByText("No checks")).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "Reopen #131" })).toHaveTextContent("Reopen");
    expect(within(row).queryByRole("button", { name: /^Close #/ })).toBeNull();
  });

  it("pr-list-no-review-data: with every row's details in and no reviewer or review of yours, those two columns are left out", async () => {
    detailsBy = {
      142: { requested_reviewers: [], viewer_review_state: "none", comment_count: 3 },
      139: { requested_reviewers: [], viewer_review_state: "none", comment_count: 12 },
      3: { requested_reviewers: [], viewer_review_state: "none", comment_count: 1 },
      57: { requested_reviewers: [], viewer_review_state: "none", comment_count: 0 },
    };
    await show(board());
    await waitFor(() => expect(document.querySelector(".pulls-table")).toHaveAttribute("data-no-reviewers"));
    const table = document.querySelector(".pulls-table")!;
    expect(table).toHaveAttribute("data-no-review");
    // Checks, comments and Updated stay.
    expect(within(rowOf("Return to the page people came from")).getByText("Passing")).toBeInTheDocument();
    expect(rowOf("Return to the page people came from").querySelector(".pull-count")).toHaveTextContent("3");
    expect(rowOf("Return to the page people came from").querySelector(".pull-age")).toHaveTextContent("4m");
    expect(headText()).toContain("Updated");
  });
});

describe("the details cells of a row", () => {
  it("pr-row-variants: every data state a row's cells can draw", async () => {
    const counts = (total: number, passing: number, failing: number, running: number, failing_names: string[]) => ({ total, passing, failing, running, failing_names });
    const rows = [
      entry(142, "eng", { title: "Return to the page people came from", checks_state: "fail", checks: counts(4, 3, 1, 0, ["e2e (macOS)"]) }),
      entry(139, "eng", { title: "Project icon picker", checks_state: "fail", checks: counts(4, 1, 3, 0, ["e2e (macOS)", "e2e (Linux)", "docs build"]) }),
      entry(138, "eng", { title: "Usage cost filters", checks_state: "pending", checks: counts(4, 0, 0, 2, []) }),
      entry(137, "eng", { title: "Settings scoped rows" }),
      entry(3, "plan", { title: "Calendar feed token", checks: counts(4, 2, 0, 0, []) }),
      entry(131, "eng", { title: "Rename workspace", checks: counts(2, 0, 0, 0, []), checks_state: null }),
      entry(136, "plan", { title: "Flaky E2E shard", checks: counts(0, 0, 0, 0, []), checks_state: null }),
      entry(140, "eng", { title: "Docs for the login flow" }),
      entry(57, "engine", { title: "Footer links", url: "https://gitlab.com/o/r/-/merge_requests/57", checks: undefined, checks_state: null }),
    ];
    const team = { kind: "team", name: "web" };
    detailsBy = {
      142: { requested_reviewers: people as never, viewer_review_state: "approved", comment_count: 12 },
      139: { requested_reviewers: people as never, viewer_review_state: "changes_requested", comment_count: 3 },
      138: { requested_reviewers: people as never, viewer_review_state: "commented", comment_count: 1 },
      137: { requested_reviewers: people as never, viewer_review_state: "dismissed", comment_count: 2 },
      3: { requested_reviewers: [people[0], team] as never, viewer_review_state: "pending", comment_count: 5 },
      131: { requested_reviewers: [{ kind: "user", name: "me" }, ...people.slice(0, 2)] as never, viewer_review_state: "none" },
      136: { requested_reviewers: people as never, viewer_review_state: "none", comment_count: 1 },
      140: { requested_reviewers: people as never, viewer_review_state: "none" },
      57: {},
    };
    await show(listOf(...rows));
    await waitFor(() => expect(within(rowOf("Return to the page people came from")).getByText("You approved")).toBeInTheDocument());
    const check = (title: string, word: string) => expect((rowOf(title).querySelector(".pull-checks-cell .pull-res-word")?.textContent ?? "").replace(/^Checks /, "")).toBe(word);
    check("Return to the page people came from", "Failing · e2e (macOS)");
    check("Project icon picker", "Failing · e2e (macOS) +2");
    check("Usage cost filters", "Running · 2 of 4");
    check("Settings scoped rows", "Passing");
    check("Calendar feed token", "Passing · 2 skipped");
    check("Rename workspace", "No checks ran");
    check("Flaky E2E shard", "No checks");
    // A failing job list is the tooltip of the Checks cell.
    const tip = rowOf("Project icon picker").querySelector(".pull-checks-cell [role=tooltip]")!;
    expect(tip).toHaveTextContent("Failing");
    for (const job of ["e2e (macOS)", "e2e (Linux)", "docs build"]) expect(tip).toHaveTextContent(job);
    const mine = (title: string) => rowOf(title).querySelector(".pull-yours-cell")!;
    expect(mine("Return to the page people came from")).toHaveTextContent("You approved");
    expect(mine("Project icon picker")).toHaveTextContent("You requested changes");
    expect(mine("Usage cost filters")).toHaveTextContent("You commented");
    expect(mine("Settings scoped rows")).toHaveTextContent("Your review was dismissed");
    expect(mine("Calendar feed token")).toHaveTextContent("Finish your review");
    expect(mine("Rename workspace")).toHaveTextContent("Review requested");
    expect(rowOf("Calendar feed token").querySelector(".pull-reviewers-cell [role=tooltip]")).toHaveTextContent("riley, @web");
    expect(rowOf("Calendar feed token").querySelector(".pull-av-team")).not.toBeNull();
    expect(rowOf("Return to the page people came from").querySelector(".pull-comments-cell [role=tooltip]")).toHaveTextContent("12 comments, including review comments");
    expect(rowOf("Flaky E2E shard").querySelector(".pull-count")).toHaveTextContent("1");
    // The forge that gives no counts: an en dash with the reason in every cell it cannot fill.
    const gitlab = rowOf("Footer links");
    expect(gitlab.querySelector(".pull-checks-cell [role=tooltip]")).toHaveTextContent("GitLab doesn’t provide check counts here.");
    expect(within(gitlab).getAllByText("—")).toHaveLength(4);
  });

  it("pr-row-tooltips: a cell the forge cannot fill is an en dash that names the forge and the missing field", async () => {
    const pulls = [
      entry(57, "engine", { title: "Footer links", url: "https://gitlab.com/o/r/-/merge_requests/57" }),
      entry(3, "plan", { title: "Calendar feed token", author: "sam" }),
      entry(58, "engine", { title: "Pin the CI image", url: "https://gitlab.com/o/r/-/merge_requests/58", head: "chore/ci-image" }),
    ];
    detailsBy = { 57: {}, 3: { requested_reviewers: people as never, comment_count: 2 }, 58: {} };
    await show(listOf(...pulls), "Footer links");
    await waitFor(() => expect(rowOf("Calendar feed token").querySelector(".pull-count")).toHaveTextContent("2"));
    const tip = (title: string, cell: string) => rowOf(title).querySelector(`.${cell} [role=tooltip]`)?.textContent;
    expect(tip("Footer links", "pull-reviewers-cell")).toBe("GitLab doesn’t provide reviewers here.");
    expect(tip("Pin the CI image", "pull-comments-cell")).toBe("GitLab doesn’t provide comment counts here.");
    expect(tip("Pin the CI image", "pull-reviewers-cell")).toBe("GitLab doesn’t provide reviewers here.");
    // The app names the field "your review" where the frame says "review state".
    expect(tip("Calendar feed token", "pull-yours-cell")).toBe("GitHub doesn’t provide your review here.");
    expect(within(rowOf("Calendar feed token")).getAllByText("—")).toHaveLength(1);
    expect(within(rowOf("Footer links")).getByText("Passing")).toBeInTheDocument();
  });
});

describe("the toolbar's header line", () => {
  it("pr-tb-refreshing: Refresh says Refreshing in the header and marks the button busy while the read runs", async () => {
    await show(board());
    let finish!: (list: PullList) => void;
    vi.mocked(pullsApi.list).mockReturnValue(new Promise<PullList>((resolve) => { finish = resolve; }));
    fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Refreshing"));
    expect(screen.getByRole("button", { name: "Refresh" })).toHaveAttribute("aria-busy", "true");
    // The rows stay while it reads, and the pills keep their counts.
    expect(screen.getByText("Project icon picker")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open · 4" })).toBeInTheDocument();
    await act(async () => finish(board()));
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent(/^Updated/));
  });

  it("pr-tb-empty: a project and a filter that match nothing say No pull requests in the project, keep the chips, and Clear filters brings the rows back", async () => {
    vi.spyOn(pullsApi, "list").mockResolvedValue(listOf(entry(142, "eng", { title: "Return to the page people came from" })));
    render(<PullsPage />);
    await screen.findByText("Return to the page people came from");
    fireEvent.click(screen.getByRole("button", { name: "All projects" }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: /^orbyn-engineering/ }));
    fireEvent.click(screen.getByRole("button", { name: "Filters" }));
    fireEvent.click(await screen.findByRole("checkbox", { name: "Failing" }));
    expect(await screen.findByText("No pull requests")).toBeInTheDocument();
    expect(screen.getByText("No pull requests in orbyn-engineering match these filters.")).toBeInTheDocument();
    expect(within(screen.getByRole("group", { name: "Active filters" })).getByText("Checks: failing")).toBeInTheDocument();
    expect(screen.queryByText("Return to the page people came from")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByText("Return to the page people came from")).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Active filters" })).toBeNull();
    expect(screen.getByRole("button", { name: "All projects" })).toBeInTheDocument();
  });
});

describe("the Pull requests page", () => {
  it("pulls: the open list draws four rows with their state words, checks, review words, your review, comment counts and ages", async () => {
    detailsBy = {
      142: { requested_reviewers: [{ kind: "user", name: "me" }, ...people.slice(0, 1)] as never, viewer_review_state: "none", comment_count: 2 },
      139: { requested_reviewers: people.slice(0, 1) as never, viewer_review_state: "none", comment_count: 1 },
      3: { requested_reviewers: people.slice(1, 2) as never, viewer_review_state: "approved", comment_count: 4 },
      57: { requested_reviewers: [] as never, viewer_review_state: "none", comment_count: 0 },
    };
    await show(
      board({ checks_state: "pending", // 4 of 6 checks have finished and 2 still run: the row counts the finished ones.
      checks: { total: 6, passing: 4, failing: 0, running: 2, failing_names: [] } }),
    );
    await waitFor(() => expect(rowOf("Return to the page people came from").querySelector(".pull-yours-cell")).toHaveTextContent("Review requested"));
    expect(screen.getByRole("heading", { name: "Pull requests" })).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(/^Updated/);
    expect(screen.getByRole("button", { name: "Refresh" })).toBeInTheDocument();
    // The quick filters, the search and the three menus above the table.
    expect(screen.getByRole("button", { name: "Open · 4" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Drafts · 1" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Merged" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Closed" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Search pull requests" })).toHaveAttribute("placeholder", "Search, or label:bug");
    expect(screen.getByRole("button", { name: "All projects" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Filters" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sort: Updated" })).toBeInTheDocument();
    for (const name of ["Title and state", "Checks", "Reviewers", "Your review", "Updated"]) expect(headText()).toContain(name);

    const first = rowOf("Return to the page people came from");
    expect(metaLine(first)).toBe("#142 · fix/login · orbyn-engineering · riley");
    expect(within(first).getByText("Running · 4 of 6")).toBeInTheDocument();
    expect(first.querySelector(".pull-count")).toHaveTextContent("2");
    expect(first.querySelector(".pull-age")).toHaveTextContent("4m");
    // Review requested is the act tone, on the row that asks the signed-in login only.
    expect(first.querySelector(".pull-mine")).toHaveAttribute("data-tone", "act");

    const second = rowOf("Project icon picker");
    expect(metaLine(second)).toBe("#139 · feat/icon-picker · orbyn-engineering · mika");
    expect((second.querySelector(".pull-checks-cell .pull-res-word")?.textContent ?? "").replace(/^Checks /, "")).toBe("Failing");
    expect(second.querySelector(".pull-rword")).toHaveTextContent("Changes");
    expect(second.querySelector(".pull-count")).toHaveTextContent("1");
    expect(second.querySelector(".pull-age")).toHaveTextContent("2h");

    const third = rowOf("Calendar feed token");
    expect(metaLine(third)).toBe("#3 · feat/calendar · orbyn-planner · sam");
    expect((third.querySelector(".pull-checks-cell .pull-res-word")?.textContent ?? "").replace(/^Checks /, "")).toBe("Passing");
    expect(third.querySelector(".pull-rword")).toHaveTextContent("Approved");
    expect(third.querySelector(".pull-yours-cell")).toHaveTextContent("You approved");
    expect(third.querySelector(".pull-age")).toHaveTextContent("1d");

    const draft = rowOf("Footer links");
    expect(metaLine(draft)).toBe("#57 · fix/footer · orbyn-engine · mika");
    expect(within(draft).getByText("Draft")).toHaveClass("pull-state-word");
    expect(within(draft).getByText("No checks")).toBeInTheDocument();
    expect(draft.querySelector(".pull-age")).toHaveTextContent("3d");
  });
});
