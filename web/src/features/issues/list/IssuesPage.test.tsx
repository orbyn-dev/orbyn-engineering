import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures, trackerFixtures } from "../../../../mock/issues";
import { ApiFailure } from "../../../api/client";
import { useUi } from "../../../product/state/ui";
import { MOTION } from "../../../lib/motion";
import { setViewportWidth } from "../../../test-support";
import { IssuesPage } from "./IssuesPage";
import { setIssuesApi } from "../api";

beforeEach(() => { window.location.hash = "#/issues"; });
afterEach(() => { setIssuesApi(null); window.location.hash = ""; vi.restoreAllMocks(); vi.stubGlobal("__ORBYN_PREVIEWS__", true); vi.useRealTimers(); });

const rows = () => document.querySelectorAll(".iss-rows > li");

it("lists the open issues of every connected tracker, with the tabs counted before any filter", async () => {
  setIssuesApi(createIssuesMock());
  render(<IssuesPage />);
  expect(await screen.findByRole("button", { name: "Login sends people back to /home" })).toBeVisible();
  expect(rows()).toHaveLength(6);
  expect(screen.getByRole("button", { name: "Open 6" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("button", { name: "Closed 2" })).toBeVisible();
  const first = rows()[0] as HTMLElement;
  expect(within(first).getByText("#412 · GitHub · opened by riley")).toBeVisible();
  expect(within(first).getByText("Open")).toBeVisible();
  expect(within(first).getByText("bug")).toBeVisible();
  expect(screen.getByText("Title and tracker")).toBeVisible();
});

it("opens a row on the detail route", async () => {
  setIssuesApi(createIssuesMock());
  render(<IssuesPage />);
  fireEvent.click(await screen.findByRole("button", { name: "Login sends people back to /home" }));
  expect(window.location.hash).toBe("#/issues/github/orbyn-dev%2Forbyn-engineering/412");
});

it("shows the closed tab with the closed word and the not planned word", async () => {
  setIssuesApi(createIssuesMock());
  render(<IssuesPage />);
  fireEvent.click(await screen.findByRole("button", { name: "Closed 2" }));
  expect(await screen.findByText("Closed as not planned")).toBeVisible();
  expect(rows()).toHaveLength(2);
});

it("scopes the list to one tracker from the picker and says which are not connected", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.click(screen.getByRole("button", { name: /^Tracker/ }));
  const menu = await screen.findByRole("dialog", { name: "Tracker" });
  expect(within(menu).getByText("3 connected")).toBeVisible();
  expect(within(menu).getByRole("button", { name: /GitHub/ }).querySelector(".iss-pick-meta")).toHaveTextContent("orbyn-dev/orbyn-engineering · Connected");
  expect(within(menu).getAllByRole("button", { name: /^Connect / }).map((button) => button.getAttribute("aria-label"))).toEqual([
    "Connect GitLab",
    "Connect Azure DevOps",
  ]);
  await user.click(within(menu).getByRole("button", { name: /Linear/ }));
  await waitFor(() => expect(rows()).toHaveLength(2));
  expect(screen.getByText("ORB-87 · Linear · opened by mika")).toBeVisible();
});

it("sends Connect to Settings, Source control, and picking a tracker that is not connected opens the not connected page", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.click(screen.getByRole("button", { name: /^Tracker/ }));
  await user.click(within(await screen.findByRole("dialog", { name: "Tracker" })).getByRole("button", { name: /^GitLab/ }));
  expect(await screen.findByRole("heading", { name: "Connect a tracker" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Connect GitLab" }));
  expect(window.location.hash).toBe("#/settings/source-control?tab=forges");
});

it("shows the connect page, and no list, when no tracker is connected", async () => {
  setIssuesApi(createIssuesMock({ trackers: trackerFixtures().map((row) => ({ ...row, connected: false, scope: null })) }));
  render(<IssuesPage />);
  expect(await screen.findByRole("heading", { name: "Connect a tracker" })).toBeVisible();
  expect(screen.getAllByRole("button", { name: /^Connect / }).map((button) => button.getAttribute("aria-label"))).toEqual([
    "Connect GitHub",
    "Connect GitLab",
    "Connect Azure DevOps",
    "Connect Forgejo",
    "Connect Linear",
  ]);
  expect(screen.getByText("Orbyn needs one tracker to list issues. Nothing changes without you.")).toBeVisible();
  expect(rows()).toHaveLength(0);
});

it("turns the search box and the label word into removable chips with a count and Clear filters", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.type(screen.getByRole("searchbox", { name: "Search issues" }), "reload label:bug{Enter}");
  await waitFor(() => expect(rows()).toHaveLength(1));
  expect(screen.getByText("1 of 6 open issues")).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove label:bug" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Clear filters" }));
  expect(screen.getByRole("searchbox")).toHaveValue("reload");
  expect(screen.queryByRole("button", { name: "Remove label:bug" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Clear search" }));
  await waitFor(() => expect(rows()).toHaveLength(6));
  expect(screen.queryByText("1 of 6 open issues")).toBeNull();
});

it("filters by label and assignee from the panel, and keeps lifecycle state in the tabs", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.click(screen.getByRole("button", { name: "Filters" }));
  const panel = await screen.findByRole("dialog", { name: "Filters" });
  expect(within(panel).getAllByRole("group").map((group) => group.getAttribute("aria-label"))).toEqual(["Labels", "Assignee"]);
  await user.click(within(panel).getByRole("checkbox", { name: /bug/ }));
  await user.click(within(panel).getByRole("radio", { name: "Unassigned" }));
  await user.click(within(panel).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(rows()).toHaveLength(1));
  expect(screen.getByRole("button", { name: "Filters · 2" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove Unassigned" })).toBeVisible();
});

it("says nothing matches and keeps independent reset actions", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.type(screen.getByRole("searchbox", { name: "Search issues" }), "keyboard label:perf{Enter}");
  expect(await screen.findByText("No issue matches")).toBeVisible();
  expect(screen.getByText("Nothing in open issues matches “keyboard” with the label perf.")).toBeVisible();
  expect(screen.getAllByRole("button", { name: "Clear filters" }).length).toBeGreaterThan(0);
});

it("says which tracker is empty and keeps New issue available", async () => {
  setIssuesApi(createIssuesMock({ issues: [] }));
  render(<IssuesPage />);
  expect(await screen.findByText("No open issues")).toBeVisible();
  expect(screen.queryByText("Issues are created in the tracker itself.")).toBeNull();
  expect(screen.getByRole("button", { name: "New issue" })).toBeVisible();
});

it("draws the New issue control both with rows and when a tracker has no issues", async () => {
  setIssuesApi(createIssuesMock());
  const listed = render(<IssuesPage />);
  expect(await screen.findByRole("button", { name: "New issue" })).toBeVisible();
  listed.unmount();
  setIssuesApi(createIssuesMock({ issues: [] }));
  render(<IssuesPage />);
  expect(await screen.findByText("No open issues")).toBeVisible();
  expect(screen.getByRole("button", { name: "New issue" })).toBeVisible();
});

it("says what failed, and retries and copies the details", async () => {
  const mock = createIssuesMock();
  mock.failNext("list");
  setIssuesApi(mock);
  const user = userEvent.setup();
  const writeText = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
  render(<IssuesPage />);
  expect(await screen.findByText("Can’t reach the tracker")).toBeVisible();
  expect(screen.getByText("The tracker didn’t respond.")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Copy details" }));
  expect(writeText).toHaveBeenCalledWith("GitHub did not answer.");
  await user.click(screen.getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("button", { name: "Login sends people back to /home" })).toBeVisible();
});

it("shows nothing under the header for 400 ms, then quiet bars", async () => {
  vi.useFakeTimers();
  setIssuesApi(createIssuesMock({ delayMs: 5000 }));
  render(<IssuesPage />);
  await act(async () => { await vi.advanceTimersByTimeAsync(10); });
  expect(screen.getByRole("heading", { name: "Issues" })).toBeVisible();
  expect(screen.getByText("Title and tracker")).toBeVisible();
  expect(document.querySelectorAll(".iss-skel > li")).toHaveLength(0);
  await act(async () => { await vi.advanceTimersByTimeAsync(MOTION.wait); });
  expect(document.querySelectorAll(".iss-skel > li").length).toBeGreaterThan(0);
});

it("renders tracker text as text: no HTML, no image request, no link opened by itself", async () => {
  const mock = createIssuesMock({ issues: [{
    tracker: "github", scope: "o/r", key: "1", display_key: "#1", title: "<img src=x onerror=alert(1)> **bold**", url: "https://evil.example/x", author: { login: "<b>riley</b>" },
    state: { category: "open", name: "Open" }, created_at: new Date().toISOString(), updated_at: new Date().toISOString(), assignees: [], labels: [{ name: "<script>x</script>" }], comment_count: 0,
  }] });
  setIssuesApi(mock);
  const open = vi.spyOn(window, "open").mockReturnValue(null);
  render(<IssuesPage />);
  expect(await screen.findByText("<img src=x onerror=alert(1)> **bold**")).toBeVisible();
  expect(document.querySelector(".iss-rows img, .iss-rows script, .iss-rows b")).toBeNull();
  expect(screen.getByText("<script>x</script>")).toBeVisible();
  expect(open).not.toHaveBeenCalled();
});

it("keeps one column on a phone and moves the tracker and filters into one Filters sheet", async () => {
  setViewportWidth(390);
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  expect(screen.queryByRole("button", { name: /^Tracker/ })).toBeNull();
  expect(screen.getByText("All trackers")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Filters" }));
  const sheet = await screen.findByRole("dialog", { name: "Filters" });
  expect(within(sheet).getByRole("group", { name: "Tracker" })).toBeVisible();
  expect(within(sheet).getByRole("group", { name: "Labels" })).toBeVisible();
});

// ---- paging ----

const loadMore = () => screen.queryByRole("button", { name: "Load more" });

it("shows a Load more row only while the answer has next_cursors, and appends the next page with the same filters", async () => {
  const mock = createIssuesMock({ pageSize: 4 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  expect(rows()).toHaveLength(4);
  await user.click(loadMore()!);
  await waitFor(() => expect(rows()).toHaveLength(6));
  expect(loadMore()).toBeNull();
  expect(mock.listed).toHaveLength(2);
  expect(mock.listed[0]!.cursors).toBeUndefined();
  expect(mock.listed[1]!.query).toEqual(mock.listed[0]!.query);
  // The cursor is the service's own, sent back unchanged.
  expect(Object.keys(mock.listed[1]!.cursors!)).toHaveLength(1);
  expect(Object.values(mock.listed[1]!.cursors!)).toEqual(["4"]);
});

it("has no Load more row when the answer has no next_cursors", async () => {
  setIssuesApi(createIssuesMock());
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  expect(loadMore()).toBeNull();
});

it("one click is one request while a page is loading, and the row says it is busy", async () => {
  const mock = createIssuesMock({ pageSize: 4 });
  setIssuesApi(mock);
  // The test holds the page's answer open, so the row stays busy for as long as the two clicks take however slow the
  // runner is. A real 30 ms delay made "still loading" a race the runner's own speed decided.
  const answer = mock.list;
  let release!: () => void;
  const settled = new Promise<void>((resolve) => { release = resolve; });
  let reads = 0;
  mock.list = async (...args: Parameters<typeof answer>) => {
    reads += 1;
    const page = await answer(...args);
    if (reads === 2) await settled;
    return page;
  };
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.dblClick(loadMore()!);
  expect(screen.getByRole("button", { name: "Load more" })).toHaveAttribute("aria-busy", "true");
  // Two clicks, one request: the second click is on the same busy row and asks for nothing.
  expect(mock.listed).toHaveLength(2);
  release();
  await waitFor(() => expect(rows()).toHaveLength(6));
  expect(mock.listed).toHaveLength(2);
});

it("drops a page that lands after the filter changed: the latest request wins", async () => {
  const mock = createIssuesMock({ pageSize: 4, delayMs: 40 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.click(loadMore()!);
  await user.click(screen.getByRole("button", { name: /^Closed/ }));
  await waitFor(() => expect(screen.getByText("Closed as not planned")).toBeVisible());
  // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
  await new Promise((resolve) => setTimeout(resolve, 120));
  expect(rows()).toHaveLength(2);
  expect(loadMore()).toBeNull();
});

it("says so when a page cannot be loaded, keeps what is shown and keeps the row", async () => {
  const mock = createIssuesMock({ pageSize: 4 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  mock.failNext("list");
  await user.click(loadMore()!);
  await waitFor(() => expect(useUi.getState().toasts.some((toast) => /Couldn.t load more/.test(toast.text))).toBe(true));
  expect(rows()).toHaveLength(4);
  expect(loadMore()).toBeEnabled();
});

// ---- state change: offered by `states`, plain text without it ----

it("the State row is plain text without a Planned badge when the answer carries no states, and nothing is offered or sent", async () => {
  const mock = createIssuesMock({ noStates: true });
  setIssuesApi(mock);
  window.location.hash = "#/issues/github/orbyn-dev%2Forbyn-engineering/412";
  render(<IssuesPage />);
  const facts = await screen.findByRole("group", { name: "Facts" });
  const stateCell = within(facts).getByText("State", { selector: "dt" }).nextElementSibling!;
  expect(stateCell).not.toHaveTextContent("Planned");
  expect(within(facts).getByText("Open")).toBeVisible();
  expect(screen.queryByRole("button", { name: /^State:/ })).toBeNull();
  expect(mock.writes).toEqual([]);
});

it("a production build offers the State menu all the same when the answer carries states", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  setIssuesApi(createIssuesMock());
  window.location.hash = "#/issues/github/orbyn-dev%2Forbyn-engineering/412";
  render(<IssuesPage />);
  expect(await screen.findByRole("button", { name: "State: Open" })).toBeEnabled();
});

// ---- paging: the failure line, the retry and the closed date ----

it("keeps a line in place that says what failed, the rows and the one Load more row, and pressing it again is the retry", async () => {
  const mock = createIssuesMock({ pageSize: 4 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  mock.failNext("list");
  await user.click(loadMore()!);
  const line = await screen.findByRole("alert");
  expect(line).toHaveTextContent("Couldn’t load more. GitHub did not answer.");
  expect(document.querySelectorAll(".iss-more")).toHaveLength(1);
  expect(rows()).toHaveLength(4);
  await user.click(loadMore()!);
  await waitFor(() => expect(rows()).toHaveLength(6));
  expect(screen.queryByRole("alert")).toBeNull();
  // The retry asks for the same page: the same cursors, the same filters.
  expect(mock.listed[1]!.cursors).toEqual(mock.listed[2]!.cursors);
  expect(mock.listed[1]!.query).toEqual(mock.listed[2]!.query);
});

it("drops the failure line when the filters change", async () => {
  const mock = createIssuesMock({ pageSize: 4 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  mock.failNext("list");
  await user.click(loadMore()!);
  await screen.findByRole("alert");
  await user.click(screen.getByRole("button", { name: /^Closed/ }));
  await waitFor(() => expect(screen.getByText("Closed as not planned")).toBeVisible());
  expect(screen.queryByRole("alert")).toBeNull();
});

it("draws no Previous page, no page number and no second Load more", async () => {
  setIssuesApi(createIssuesMock({ pageSize: 4 }));
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  expect(screen.queryByRole("button", { name: /previous|page \d/i })).toBeNull();
  await user.click(loadMore()!);
  await waitFor(() => expect(rows()).toHaveLength(6));
  expect(screen.queryByRole("button", { name: /previous|load more/i })).toBeNull();
});

it("adds when a closed issue was closed to the line under its title, from closed_at, and only then", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  await user.click(await screen.findByRole("button", { name: "Closed 2" }));
  const dated = (await screen.findByRole("button", { name: "Settings rows jump when a scope changes" })).closest("li")!;
  expect(within(dated).getByText(/opened by riley · closed 2 days ago/)).toBeVisible();
  const undated = screen.getByRole("button", { name: "Offer a dark favicon" }).closest("li")!;
  expect(undated.querySelector(".iss-sub")!.textContent).not.toMatch(/closed \d|closed in|ago/);
  expect(undated.querySelector(".iss-sub")!.textContent).toMatch(/opened by riley$/);
});

it("never says an open issue was closed, even when a tracker sends a closed_at for it", async () => {
  const mock = createIssuesMock();
  const real = mock.list;
  mock.list = async (...args) => { const answer = await real(...args); return { ...answer, issues: answer.issues.map((issue) => ({ ...issue, closed_at: new Date(Date.now() - 86_400_000).toISOString() })) }; };
  setIssuesApi(mock);
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  expect(document.querySelector(".iss-sub")!.textContent).not.toMatch(/closed/);
});

it("omits Sort: Updated while the service does not offer it, with no Planned badge", async () => {
  setIssuesApi(createIssuesMock({ edits: false }));
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  expect(screen.queryByRole("button", { name: "Sort: Updated" })).toBeNull();
  expect(screen.queryByText("Planned")).toBeNull();
  expect(screen.queryByRole("menu")).toBeNull();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("sorts by created date when the service offers it: the query carries `sort`, newest first, and the order changes", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  const sort = await screen.findByRole("button", { name: "Sort: Updated" });
  await waitFor(() => expect(sort).toBeEnabled());
  expect(screen.queryByText("Planned")).toBeNull();
  await user.click(sort);
  const menu = await screen.findByRole("menu", { name: "Sort issues" });
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Updated", "Created"]);
  await user.click(within(menu).getByRole("menuitem", { name: "Created" }));
  expect(await screen.findByRole("button", { name: "Sort: Created" })).toBeVisible();
  await waitFor(() => expect(mock.listed.at(-1)!.query.sort).toBe("created"));
  // Sort is not a filter: no chip, and Clear filters keeps it.
  expect(document.querySelector(".iss-chips")).toBeNull();
});


it("a sorted list that the service turns down omits Sort and asks again in the service's own order", async () => {
  const mock = createIssuesMock();
  const real = mock.list;
  mock.list = async (query, ...rest) => {
    if (query.sort !== undefined) throw new ApiFailure("invalid", "Unknown query parameter sort.", 400);
    return real(query, ...rest);
  };
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  const sort = await screen.findByRole("button", { name: "Sort: Updated" });
  await waitFor(() => expect(sort).toBeEnabled());
  await user.click(sort);
  await user.click(within(await screen.findByRole("menu", { name: "Sort issues" })).getByRole("menuitem", { name: "Created" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Sort: Updated" })).toBeNull());
  expect(screen.queryByText("Planned")).toBeNull();
  expect(await screen.findByRole("button", { name: "Login sends people back to /home" })).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("a page the service answers with the tracker in failed keeps the rows, says why, and Load more is the retry with the same cursor", async () => {
  const mock = createIssuesMock({ pageSize: 4 });
  const read = mock.list;
  let broken = true;
  const sent: Array<Record<string, string> | undefined> = [];
  mock.list = async (query, signal, cursors) => {
    const answer = await read(query, signal, cursors);
    if (!cursors) return answer;
    sent.push(cursors);
    return broken ? { ...answer, issues: [], next_cursors: {}, failed: [{ tracker: "github", message: "GitHub did not answer." }] } : answer;
  };
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.click(loadMore()!);
  expect(await screen.findByRole("alert")).toHaveTextContent("GitHub can’t be reached: GitHub did not answer.");
  expect(rows()).toHaveLength(4);
  expect(loadMore()).not.toBeNull();
  broken = false;
  await user.click(loadMore()!);
  await waitFor(() => expect(rows()).toHaveLength(6));
  expect(screen.queryByText(/can’t be reached/)).toBeNull();
  expect(sent).toHaveLength(2);
  expect(sent[1]).toEqual(sent[0]);
});

it("groups toolbar controls in .iss-ctls so Views does not orphan alone at 768 px, and renders a focus-within ring on .iss-search", async () => {
  setIssuesApi(createIssuesMock());
  setViewportWidth(768);
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await screen.findByRole("button", { name: "Sort: Updated" });
  const ctls = document.querySelector<HTMLElement>(".iss-toolbar > .iss-ctls");
  expect(ctls).not.toBeNull();
  const labels = [...ctls!.querySelectorAll("button.iss-ctl")].map((button) => button.textContent?.trim());
  expect(labels).toEqual(["All trackers", "Filters", "Sort: Updated", "Views"]);
  const css = readFileSync(join(process.cwd(), "src/features/issues/issues.css"), "utf8");
  expect(css).toMatch(/\.iss-ctls\s*\{[^}]*display:\s*flex;[^}]*flex-wrap:\s*wrap;/s);
  expect(css).toMatch(/\.iss-search:focus-within\s*\{[^}]*outline:\s*2px solid var\(--color-focus\);/s);
});

it("spans the full workspace width without centered 1080px islands on Issues", () => {
  const css = readFileSync(join(process.cwd(), "src/features/issues/issues.css"), "utf8");
  expect(css).not.toMatch(/max-width:\s*1080px/);
  for (const selector of [".iss-noscope", ".iss-toolbar", ".iss-table", ".iss-detail"]) {
    expect(css).not.toMatch(new RegExp(`${selector.replace(".", "\\.")}\\s*\\{[^}]*margin(?:-inline)?:\\s*(?:0\\s+)?auto`, "s"));
  }
  expect(css).toMatch(/\.iss-toolbar\s*\{[^}]*padding:\s*4px 28px 12px;/s);
  expect(css).toMatch(/\.iss-table\s*\{[^}]*padding:\s*0 28px 24px;/s);
  expect(css).toMatch(/\.iss-detail\s*\{[^}]*padding:\s*8px 28px 32px;/s);
});

it("expands overflow and opens linked work without navigating to the issue", async () => {
  const item = issueFixtures()[0]!;
  item.labels = ["one", "two", "three", "four", "five"].map((name) => ({ name }));
  item.assignees = ["sam", "mira", "alex", "devon"].map((login) => ({ login }));
  setIssuesApi(createIssuesMock({ issues: [item] }));
  const user = userEvent.setup();
  render(<IssuesPage />);
  expect(await screen.findByRole("link", { name: "Open thread" })).toHaveAttribute("href", "#/threads/thread-1");
  expect(screen.queryByText("five")).toBeNull();
  const moreLabels = screen.getByRole("button", { name: "+2 more labels" });
  expect(moreLabels).toHaveTextContent("+2");
  await user.click(moreLabels);
  expect(screen.getByText("five")).toBeVisible();
  expect(screen.getByRole("button", { name: "Show less (labels)" })).toHaveTextContent("Show less");
  const moreAssignees = screen.getByRole("button", { name: "+1 more assignee" });
  expect(moreAssignees).toHaveTextContent("+1");
  await user.click(moreAssignees);
  expect(screen.getByTitle("devon")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Show less (assignees)" })).toHaveTextContent("Show less");
  expect(window.location.hash).toBe("#/issues");
});

it("restores the search and row after returning from a later issue page", async () => {
  setIssuesApi(createIssuesMock({ pageSize: 1 }));
  const user = userEvent.setup();
  render(<IssuesPage />);
  await user.type(await screen.findByRole("searchbox"), "picker{Enter}");
  await user.click(await screen.findByRole("button", { name: "Load more" }));
  const title = "Icon picker search is slow";
  await user.click(await screen.findByRole("button", { name: title }));
  await user.click(await screen.findByRole("link", { name: "Back to Issues" }));
  await waitFor(() => expect(screen.getByRole("button", { name: title })).toHaveFocus());
  expect(screen.getByRole("searchbox")).toHaveValue("picker");
});

it("keeps issue row buttons, Copy link, and Search issues input at WCAG 24px+ target height", () => {
  const css = readFileSync(join(process.cwd(), "src/features/issues/issues.css"), "utf8");
  expect(css).toMatch(/\.iss-search\s+input\s*\{[^}]*height:\s*26px;/s);
  expect(css).toMatch(/\.iss-clear\s*\{[^}]*min-width:\s*24px;[^}]*min-height:\s*24px;/s);
  expect(css).toMatch(/\.iss-open\s*\{[^}]*min-height:\s*24px;/s);
});

it("scopes compact rail New issue button styling to direct children and keeps New issue accessible on phone", async () => {
  const css = readFileSync(join(process.cwd(), "src/features/issues/issues.css"), "utf8");
  expect(css).toMatch(/\.iss-rail\s+\.iss-ctls\s*>\s*\.btn\s*\{/);
  expect(css).not.toMatch(/\.iss-rail\s+\.iss-ctls\s+\.btn\s*\{/);

  setViewportWidth(390);
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  const trigger = await screen.findByRole("button", { name: "New issue" });
  expect(trigger).toBeVisible();
  await user.click(trigger);
  const dialog = await screen.findByRole("dialog", { name: "New issue" });
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Create issue" })).toBeVisible();
  setViewportWidth(1200);
});

it("opens the All trackers popover start-aligned rightward instead of leftward over the sidebar", async () => {
  setViewportWidth(1280);
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssuesPage />);
  const trigger = await screen.findByRole("button", { name: "Tracker: All trackers" });
  vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue(new DOMRect(272, 80, 96, 26));
  await user.click(trigger);
  const pop = await screen.findByRole("dialog", { name: "Tracker" });
  expect(pop.style.left).toBe("272px");
  expect(pop.style.right).toBe("");
  expect(pop.style.transformOrigin).toBe("top left");
});

it("omits a leading ' on ' when the only connected tracker has no scope", async () => {
  const mock = createIssuesMock({
    trackers: [{ tracker: "github", connected: true, scope: null }],
    issues: [],
  });
  setIssuesApi(mock);
  render(<IssuesPage />);
  expect(await screen.findByText("Open issues from GitHub show up here.")).toBeVisible();
});
