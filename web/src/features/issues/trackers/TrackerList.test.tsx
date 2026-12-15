import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it } from "vitest";
import { createIssuesMock, type IssuesMock } from "../../../../mock/issues";
import { IssuesPage } from "../list/IssuesPage";
import { setIssuesApi } from "../api";
import type { IssueList, IssueState, IssueSummary, TrackerKind, TrackerRow } from "../contract";
import { TRACKER_BADGES } from "../model/model";

/** t3gap-issues-list-tracker-menu and t3gap-issues-list-all: five trackers in one list, and five distinguishable badges. */

beforeEach(() => { window.location.hash = "#/issues"; });
afterEach(() => { setIssuesApi(null); window.location.hash = ""; });

const KINDS = ["github", "gitlab", "azure_devops", "forgejo", "linear"] as const;
const rows = () => Array.from(document.querySelectorAll(".iss-rows > li")) as HTMLElement[];
const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
const OPEN: IssueState = { category: "open", name: "Open" };
const allConnected = (): TrackerRow[] => KINDS.map((tracker) => ({ tracker, connected: true, scope: `${tracker}-scope`, host: null, detail: null }));

const summary = (tracker: TrackerKind, key: string, title: string, minutes: number, over: Partial<IssueSummary> = {}): IssueSummary => ({
  tracker, scope: `${tracker}-scope`, key, display_key: key, title, url: `https://example.test/${key}`, author: { login: "riley" },
  state: OPEN, created_at: minutesAgo(minutes + 3000), updated_at: minutesAgo(minutes), assignees: [], labels: [], comment_count: 0, ...over,
});

it("draws one fixed two-letter badge per tracker, and the five are distinct (GitHub and GitLab are not both GI)", async () => {
  setIssuesApi(createIssuesMock({ trackers: allConnected(), issues: [summary("github", "#1", "A", 5)] }));
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "A" });
  expect(TRACKER_BADGES).toEqual({ github: "GH", gitlab: "GL", forgejo: "FJ", azure_devops: "AZ", linear: "LN" });
  await user.click(screen.getByRole("button", { name: /^Tracker/ }));
  const menu = await screen.findByRole("dialog", { name: "Tracker" });
  const badges = Array.from(menu.querySelectorAll(".iss-badge")).map((one) => one.textContent);
  expect([...badges].sort()).toEqual(["AZ", "All", "FJ", "GH", "GL", "LN"]);
  expect(new Set(badges).size).toBe(badges.length);
  // Picking GitLab puts its own badge on the toolbar button.
  await user.click(within(menu).getByRole("button", { name: /GitLab/ }));
  await waitFor(() => expect(screen.getByRole("button", { name: /^Tracker/ }).querySelector(".iss-badge")).toHaveTextContent("GL"));
});

it("draws five trackers' rows in one list, newest update first, with the closed wording, and a strip for the tracker that is turned down", async () => {
  const user = userEvent.setup();
  const mock: IssuesMock = createIssuesMock({
    trackers: allConnected(),
    issues: [
      summary("github", "#412", "GitHub newest", 5),
      summary("azure_devops", "1042", "Azure second", 30, { state: { category: "closed", name: "Resolved", close_reason: "completed" }, closed_at: minutesAgo(30) }),
      summary("forgejo", "#7", "Forgejo third", 90),
      summary("linear", "ORB-87", "Linear fourth", 300),
      summary("github", "#377", "GitHub not planned", 600, { state: { category: "closed", name: "Closed", close_reason: "not_planned" }, closed_at: minutesAgo(600) }),
    ],
  });
  const list = mock.list;
  const failed: IssueList["failed"] = [{ tracker: "gitlab", message: "GitLab did not answer." }];
  mock.list = async (...args) => ({ ...(await list(...args)), counts: null, failed });
  setIssuesApi(mock);
  render(<IssuesPage />);
  expect(await screen.findByRole("alert")).toHaveTextContent("GitLab can’t be reached: GitLab did not answer.");
  expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  await user.click(await screen.findByRole("button", { name: /^All/ }));
  await waitFor(() => expect(rows()).toHaveLength(5));
  expect(rows().map((row) => row.querySelector(".iss-open")?.textContent)).toEqual(["GitHub newest", "Azure second", "Forgejo third", "Linear fourth", "GitHub not planned"]);
  expect(rows()[1]!.querySelector(".iss-state")).toHaveTextContent("Closed · Resolved");
  expect(rows()[4]!.querySelector(".iss-state")).toHaveTextContent("Closed as not planned");
  expect(within(rows()[2]!).getByText("#7 · Forgejo · opened by riley")).toBeVisible();
  expect(within(rows()[3]!).getByText("ORB-87 · Linear · opened by riley")).toBeVisible();
});

it("says Add the project to read its issues. on the strip of a connected tracker that has no stored scope and nothing in the list, and on no other", async () => {
  const rowsOf = allConnected().map((row) => (row.tracker === "gitlab" ? { ...row, scope: null } : row.tracker === "forgejo" ? { ...row, scope: null } : row));
  setIssuesApi(createIssuesMock({ trackers: rowsOf, issues: [summary("github", "#1", "Only GitHub has rows", 5), summary("forgejo", "#2", "Forgejo has one", 7, { scope: "forgejo-scope" })] }));
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Only GitHub has rows" });
  const lines = (await screen.findAllByRole("status")).filter((one) => one.classList.contains("iss-strip"));
  // GitLab has no scope and no row: told. Forgejo has no stored scope but its rows came, so it reads fine: not told.
  expect(lines).toHaveLength(1);
  expect(lines[0]).toHaveTextContent("GitLab: Add the project to read its issues.");
  expect(screen.queryByRole("alert")).toBeNull();
});
