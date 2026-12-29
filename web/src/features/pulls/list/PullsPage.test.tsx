import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RouteView, type PageRoute } from "../../../app/shell/routes";
import { pullsApi } from "../../../api/pulls";
import type { PullList } from "../../../api/types";
import { dataChanged } from "../../../api/shell";
import { COALESCE_MS, startDataRefresh } from "../../../lib/dataRefresh";
import { forgetKept } from "../../../lib/keptData";
import { MOTION } from "../../../lib/motion";
import { useConnection } from "../../../product/state/connection";
import { useRoute } from "../../../product/state/route";
import { setViewportWidth } from "../../../test-support";
import { PullsPage } from "./PullsPage";

let finish!: (list: PullList) => void;

beforeEach(() => {
  vi.useFakeTimers();
  // Every test here starts on the list, whatever address an earlier test navigated to.
  window.history.replaceState(null, "", "#/pulls");
  vi.spyOn(pullsApi, "list").mockReturnValue(new Promise<PullList>((resolve) => { finish = resolve; }));
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnection.setState({ crewPreview: false });
});

const skeletonRows = () => document.querySelectorAll(".pull-skel > li");

it("pr-list-loading: says Loading in the header, with the table header already there", () => {
  render(<PullsPage initialView="table" />);
  expect(screen.getByRole("status")).toHaveTextContent("Loading");
  expect(screen.getByText("Title and state")).toBeInTheDocument();
});

it("pr-list-loading: shows nothing under the header before 400 ms and 6 skeleton rows after", () => {
  render(<PullsPage initialView="table" />);
  act(() => void vi.advanceTimersByTime(MOTION.wait - 1));
  expect(skeletonRows()).toHaveLength(0);
  act(() => void vi.advanceTimersByTime(1));
  expect(skeletonRows()).toHaveLength(6);
});

it("removes the skeleton when the data arrives", async () => {
  render(<PullsPage initialView="table" />);
  act(() => void vi.advanceTimersByTime(MOTION.wait));
  expect(skeletonRows()).toHaveLength(6);
  await act(async () => finish({ pulls: [], failed: [] }));
  expect(skeletonRows()).toHaveLength(0);
});

it("keeps the desktop Filters popover at 700 px; only a phone gets the sheet", () => {
  setViewportWidth(700);
  render(<PullsPage initialView="table" />);
  fireEvent.click(screen.getByRole("button", { name: "Filters" }));
  expect(screen.getByRole("dialog", { name: "Filters" })).toBeInTheDocument();
  expect(document.querySelector(".pulls-sheet")).toBeNull();
  expect(screen.getByRole("combobox", { name: "Search people" })).toBeInTheDocument();
});

const entry = (number: number): PullList["pulls"][number] => ({
  project_id: "p",
  pull: {
    number,
    title: `Pull ${number}`,
    url: `https://github.com/o/r/pull/${number}`,
    state: "open",
    head: `feat/${number}`,
    base: "main",
    author: "riley",
    draft: false,
    updated_at: null,
    labels: [],
    review_state: null,
    checks_state: null,
  },
});

it("reads again in the background when the service says pull requests changed, with no loading state", async () => {
  forgetKept();
  const stop = startDataRefresh();
  const list = vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(1)], failed: [] });
  render(<PullsPage initialView="table" />);
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  expect(screen.getByText("Pull 1")).toBeInTheDocument();
  const before = list.mock.calls.length;
  list.mockResolvedValue({ pulls: [entry(1), entry(2)], failed: [] });
  dataChanged("pulls");
  await act(async () => void (await vi.advanceTimersByTimeAsync(COALESCE_MS)));
  expect(screen.getByText("Pull 2")).toBeInTheDocument();
  expect(screen.queryByText("Loading")).toBeNull();
  expect(screen.queryByText("Refreshing")).toBeNull();
  // A background read takes the slow lane: no foreground priority, and no forced read.
  const call = list.mock.calls[before] as unknown[];
  expect(call[3]).toBeUndefined();
  expect(call[4]).toBe(false);
  stop();
});

describe("the Crew run marker on a row", () => {
  // Only the run link read answers; every other read this page makes with no service behind it still fails.
  const linkRead = (made: number) =>
    vi.fn((input: unknown) => {
      const url = String(input);
      if (!url.includes("/api/crew/flow/run-link")) return Promise.reject(new Error("no service in this test"));
      return Promise.resolve(
        url.includes(`number=${made}`)
          ? new Response(JSON.stringify({ task: "task-redirect" }), { status: 200 })
          : new Response(JSON.stringify({ code: "not_found", message: "no task made it" }), { status: 404 }),
      );
    });

  it("marks the row whose run link the service names, and leaves the other rows bare", async () => {
    const list = vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(142), entry(143)], failed: [] });
    const fetch = linkRead(142);
    vi.stubGlobal("fetch", fetch);
    useConnection.setState({ crewPreview: true });
    render(<PullsPage initialView="table" />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(list).toHaveBeenCalled();
    // The run link read, one pull request at a time: the marker is its answer, not a guess.
    expect(fetch).toHaveBeenCalledWith("/api/crew/flow/run-link?project=p&number=142", expect.anything());
    const marks = screen.getAllByText("Crew run");
    expect(marks).toHaveLength(1);
    const marked = marks[0]!.closest("li")!;
    expect(marked).toHaveTextContent("Pull 142");
    // First on the row's metadata line, as the frame draws it, with the frame's own tooltip.
    const line = marked.querySelector("small")!;
    expect(line.firstElementChild).toBe(marks[0]);
    // The frame's tooltip promises the run page, so the marker is the control that opens it, named for it.
    expect(marks[0]).toHaveAttribute("title", "Made by a crew. Opens its run page.");
    expect(marks[0]!.tagName).toBe("BUTTON");
    expect(marks[0]).toHaveAttribute("aria-label", "Crew run. Opens the run page for #142.");
    expect(marks[0]!.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
    expect(screen.getByText("Pull 143").closest("li")).not.toHaveTextContent("Crew run");
  });

  // Exercise the actual queue boundary and its detail route transitions.
  function Shell() {
    const route = useRoute();
    return <RouteView route={route as PageRoute} needsProject={false} onScreen={() => {}} />;
  }

  const opened = async () => {
    render(<Shell />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  };

  const detailRead = (number: number) =>
    ({ pull: { number, title: `Pull ${number}`, url: `https://github.com/o/r/pull/${number}`, state: "open", head: "fix/login", base: "main", author: "riley", draft: false, updated_at: null, labels: [], review_state: null, checks_state: "pass" }, body: "", checks: [], comments: [], mergeable: "mergeable", reviewers: [], head_sha: "abc", base_sha: "def", additions: 0, deletions: 0, changed_files: 0, maintainer_can_modify: null, auto_merge: false }) as never;

  it("opens the run page when the row's marker is pressed", async () => {
    vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(142)], failed: [] });
    // The detail page's own read: this test is about which page the marker opens, not what that page then reads.
    vi.spyOn(pullsApi, "detail").mockResolvedValue(detailRead(142));
    vi.stubGlobal("fetch", linkRead(142));
    useConnection.setState({ crewPreview: true });
    await opened();
    fireEvent.click(screen.getByRole("button", { name: "More review options" }));
    expect(screen.queryByRole("button", { name: /^Crew run/ })).toBeNull();
    fireEvent.click(screen.getByRole("menuitem", { name: "Table view" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    fireEvent.click(screen.getByRole("button", { name: /^Crew run/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    // The address names the tab, so the page the shell mounts for that address opens on the Run page.
    expect(window.location.hash).toBe("#/pulls/p/142?run=1");
    expect(screen.getByRole("tab", { name: "Run" })).toHaveAttribute("aria-selected", "true");
  });

  it("opens the page for the repository the address names, and for the project's own when it names none", async () => {
    vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [], failed: [] });
    const read = vi.spyOn(pullsApi, "detail").mockResolvedValue(detailRead(7));
    vi.stubGlobal("fetch", linkRead(7));
    window.history.replaceState(null, "", "#/pulls/p/7?repo=r2");
    await opened();
    expect(read).toHaveBeenCalled();
    expect(read.mock.calls.every((call) => call[5] === "r2")).toBe(true);
    cleanup();
    read.mockClear();
    window.history.replaceState(null, "", "#/pulls/p/7");
    await opened();
    expect(read).toHaveBeenCalled();
    expect(read.mock.calls.every((call) => call[5] === undefined)).toBe(true);
  });

  it("opens a plain row on the Summary, naming no tab", async () => {
    vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(142)], failed: [] });
    vi.spyOn(pullsApi, "detail").mockResolvedValue(detailRead(142));
    vi.stubGlobal("fetch", linkRead(142));
    useConnection.setState({ crewPreview: true });
    await opened();
    fireEvent.click(screen.getByRole("option", { name: /Pull 142/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    // Every other way in names no tab, so the page opens on the Summary.
    expect(window.location.hash).toBe("#/pulls/p/142");
    expect(screen.getByRole("tab", { name: /^Summary/ })).toHaveAttribute("aria-selected", "true");
  });

  it("takes the marker away when Crew Preview turns off", async () => {
    vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(142)], failed: [] });
    vi.stubGlobal("fetch", linkRead(142));
    useConnection.setState({ crewPreview: true });
    render(<PullsPage initialView="table" />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(screen.getAllByText("Crew run")).toHaveLength(1);
    await act(async () => useConnection.setState({ crewPreview: false }));
    expect(screen.queryByText("Crew run")).toBeNull();
  });

  it("asks no Crew route and marks no row while Crew Preview is off", async () => {
    vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(142)], failed: [] });
    const fetch = linkRead(142);
    vi.stubGlobal("fetch", fetch);
    render(<PullsPage initialView="table" />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    expect(fetch.mock.calls.filter(([input]) => String(input).includes("/api/crew/"))).toHaveLength(0);
    expect(screen.queryByText("Crew run")).toBeNull();
  });
});

it("sends a real read when the person presses Refresh", async () => {
  forgetKept();
  const list = vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(1)], failed: [] });
  render(<PullsPage initialView="table" />);
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  const before = list.mock.calls.length;
  fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  const call = list.mock.calls[before] as unknown[];
  expect(call[3]).toEqual({ priority: "foreground" });
  expect(call[4]).toBe(true);
});

it("pr-tb-refreshing: Refresh says Refreshing in the header and marks the button busy while the read runs", async () => {
  forgetKept();
  const list = vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(1)], failed: [] });
  render(<PullsPage initialView="table" />);
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  expect(screen.getByText("Pull 1")).toBeInTheDocument();

  let resolveRefresh!: (next: PullList) => void;
  list.mockReturnValue(new Promise<PullList>((resolve) => { resolveRefresh = resolve; }));
  fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
  expect(screen.getByRole("status")).toHaveTextContent("Refreshing");
  expect(screen.getByRole("button", { name: "Refresh" })).toHaveAttribute("aria-busy", "true");
  expect(screen.getByText("Pull 1")).toBeInTheDocument();

  await act(async () => resolveRefresh({ pulls: [entry(1)], failed: [] }));
  expect(screen.getByRole("status")).toHaveTextContent(/^Updated/);
  expect(screen.getByRole("button", { name: "Refresh" })).not.toHaveAttribute("aria-busy", "true");
});

it("hides stale open and draft counts in the rail when signed out", async () => {
  setViewportWidth(1280);
  forgetKept();
  vi.spyOn(pullsApi, "forges").mockResolvedValue([
    { id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: false, enabled: true, accounts: [], viewer: undefined, problem: null },
  ]);
  const draft = entry(2);
  vi.spyOn(pullsApi, "list").mockResolvedValue({
    pulls: [entry(1), { ...draft, pull: { ...draft.pull, draft: true } }],
    failed: [],
  });
  render(<PullsPage />);
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  expect(screen.getByText("Sign in to see pull requests")).toBeInTheDocument();
  expect(document.querySelectorAll(".pulls-rail-pill")).toHaveLength(4);
  expect(document.querySelectorAll(".pulls-rail-pill-count")).toHaveLength(0);
});

it("navigates to Review gate directly from Pulls Table view", async () => {
  setViewportWidth(1280);
  forgetKept();
  window.location.hash = "#/pulls";
  render(<PullsPage initialView="table" />);
  await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  fireEvent.click(screen.getByRole("button", { name: "Review gate" }));
  expect(window.location.hash).toBe("#/pulls?tab=gate");
});

describe("UX-518 view-switch focus", () => {
  for (const [label, width, backLabel] of [["desktop", 1280, "Back to Reviews"], ["tablet", 900, "Back to Reviews"], ["phone", 390, "Reviews"]] as const) {
    it(`moves focus between Reviews and Table view on ${label} while loading and keeps it settled`, async () => {
      setViewportWidth(width);
      forgetKept();
      render(<PullsPage />);
      const more = screen.getByRole("button", { name: "More review options" });
      more.focus();
      fireEvent.click(more);
      const tableItem = screen.getByRole("menuitem", { name: "Table view" });
      expect(tableItem).toHaveFocus();
      fireEvent.click(tableItem);
      const back = screen.getByRole("button", { name: backLabel });
      expect(back).toHaveFocus();
      const search = screen.getByRole("textbox", { name: "Search pull requests" });
      search.focus();
      await act(async () => finish({ pulls: [entry(142)], failed: [] }));
      expect(search).toHaveFocus();
      back.focus();
      fireEvent.click(back);
      expect(screen.getByRole("button", { name: "More review options" })).toHaveFocus();
    });
  }

  it("clears a saved desktop rail row bookmark so useQueueReturn does not steal focus from Back to Reviews", async () => {
    setViewportWidth(1280);
    forgetKept();
    vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [entry(142)], failed: [] });
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ pull: entry(142).pull, body: "", checks: [], comments: [], mergeable: "mergeable", reviewers: [], head_sha: "abc", base_sha: "def", additions: 0, deletions: 0, changed_files: 0, maintainer_can_modify: null, auto_merge: false } as never);
    render(<PullsPage />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    fireEvent.click(screen.getByRole("option", { name: /Pull 142/ }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    fireEvent.click(screen.getByRole("button", { name: "More review options" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Table view" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(50)));
    expect(screen.getByRole("button", { name: "Back to Reviews" })).toHaveFocus();
  });
});

it("UX-522: withholds zero on failure/unreachable, keeps 0 on empty and stale counts on refresh error, and recovers on retry", async () => {
  setViewportWidth(1280);
  forgetKept();
  const flush = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  const list = vi.spyOn(pullsApi, "list").mockRejectedValueOnce(new Error("down"));
  render(<PullsPage />);
  await flush();
  expect(screen.getByRole("button", { name: "Open, count unavailable" })).toHaveTextContent("Open—");
  expect(screen.getByRole("button", { name: "Drafts, count unavailable" })).toHaveTextContent("Drafts—");
  list.mockResolvedValueOnce({ pulls: [], failed: [{ project_id: "p", message: "no route" }] } as never);
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  await flush();
  expect(screen.getByRole("button", { name: "Open, count unavailable" })).toBeInTheDocument();
  list.mockResolvedValueOnce({ pulls: [], failed: [] });
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  await flush();
  expect(screen.getByRole("button", { name: /^Open/ })).toHaveTextContent("Open0");
  expect(screen.getByRole("button", { name: /^Drafts/ })).toHaveTextContent("Drafts0");
  const draft = entry(2);
  list.mockResolvedValueOnce({ pulls: [entry(1), { ...draft, pull: { ...draft.pull, draft: true } }], failed: [] });
  fireEvent.click(screen.getByRole("button", { name: "Refresh reviews" }));
  await flush();
  expect(screen.getByRole("button", { name: /^Open/ })).toHaveTextContent("Open2");
  expect(screen.getByRole("button", { name: /^Drafts/ })).toHaveTextContent("Drafts1");
  list.mockRejectedValueOnce(new Error("transient"));
  fireEvent.click(screen.getByRole("button", { name: "Refresh reviews" }));
  await flush();
  expect(screen.getByRole("button", { name: /^Open/ })).toHaveTextContent("Open2");
  expect(screen.getByRole("button", { name: /^Drafts/ })).toHaveTextContent("Drafts1");
});
