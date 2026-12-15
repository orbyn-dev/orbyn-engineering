import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { setViewportWidth } from "../../../test-support";
import type { IssueState, IssueSummary, TrackerKind, TrackerRow } from "../contract";
import { IssuesPage } from "../list/IssuesPage";
import { setIssuesApi } from "../api";

/**
 * The list and the page draw every tracker's rows with the same code (issues-gitlab-*, issues-azure-*, issues-forgejo-*,
 * issues-linear-list-narrow). These tests feed each tracker's own shape (its scope, key and state names) through the mock service.
 */

beforeEach(() => { window.location.hash = "#/issues"; });
afterEach(() => { setIssuesApi(null); window.location.hash = ""; });

const at = (hash: string) => { window.location.hash = hash; render(<IssuesPage />); };
const rows = () => document.querySelectorAll(".iss-rows > li");
const OPEN: IssueState = { category: "open", name: "Open" };
const CLOSED: IssueState = { category: "closed", name: "Closed", close_reason: "completed" };
const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const summary = (tracker: TrackerKind, scope: string, key: string, title: string, over: Partial<IssueSummary> = {}): IssueSummary => ({
  tracker, scope, key, display_key: key, title, url: `https://example.test/${scope}/${key}`, author: { login: "riley" },
  state: OPEN, created_at: minutesAgo(3000), updated_at: minutesAgo(10), assignees: [], labels: [], comment_count: 0, ...over,
});

const connected = (...kinds: TrackerKind[]): TrackerRow[] => (["github", "gitlab", "azure_devops", "forgejo", "linear"] as const).map((tracker) => ({ tracker, connected: kinds.includes(tracker), scope: null, host: null, detail: null }));

it("draws GitLab rows: the key and tracker, who opened it, up to three labels, the word Open and the assignee", async () => {
  setIssuesApi(createIssuesMock({
    trackers: connected("gitlab"),
    issues: [
      summary("gitlab", "orbyn/web", "31", "Pipeline badge points at the wrong branch", { display_key: "#31", labels: [{ name: "ci" }, { name: "bug" }, { name: "lab-a" }, { name: "lab-b" }], assignees: [{ login: "mika" }] }),
      summary("gitlab", "orbyn/web", "28", "Cache key ignores the lockfile", { display_key: "#28", state: CLOSED, closed_at: minutesAgo(1500) }),
    ],
  }));
  render(<IssuesPage />);
  expect(await screen.findByRole("button", { name: "Pipeline badge points at the wrong branch" })).toBeVisible();
  expect(rows()).toHaveLength(1);
  const row = rows()[0] as HTMLElement;
  expect(within(row).getByText("#31 · GitLab · opened by riley")).toBeVisible();
  expect(row.querySelectorAll(".iss-label")).toHaveLength(3);
  expect(within(row).getByText("Open")).toBeVisible();
  expect(row.querySelector(".iss-state-name")).toBeNull();
  expect(within(row).getByTitle("mika")).toBeVisible();
});

it("draws Forgejo rows with the Open word only", async () => {
  setIssuesApi(createIssuesMock({
    trackers: connected("forgejo"),
    issues: [summary("forgejo", "orbyn/site", "7", "Footer links 404", { display_key: "#7" })],
  }));
  render(<IssuesPage />);
  expect(await screen.findByRole("button", { name: "Footer links 404" })).toBeVisible();
  expect(within(rows()[0] as HTMLElement).getByText("#7 · Forgejo · opened by riley")).toBeVisible();
  expect(document.querySelector(".iss-state-name")).toBeNull();
});

it("draws Azure DevOps rows with the tracker's own state name after the word", async () => {
  setIssuesApi(createIssuesMock({
    trackers: connected("azure_devops"),
    issues: [summary("azure_devops", "Platform", "1042", "Build agent runs out of disk", { state: { category: "open", name: "Active" }, labels: [{ name: "infra" }] })],
  }));
  render(<IssuesPage />);
  const row = (await screen.findByRole("button", { name: "Build agent runs out of disk" })).closest("li") as HTMLElement;
  expect(within(row).getByText("1042 · Azure DevOps · opened by riley")).toBeVisible();
  expect(row.querySelector(".iss-state")).toHaveTextContent("Open · Active");
});

it("draws Linear rows on a phone: the state word, Linear's own state name and the label", async () => {
  setViewportWidth(390);
  setIssuesApi(createIssuesMock({
    trackers: connected("linear"),
    issues: [summary("linear", "Orbyn team", "ORB-87", "Show Issues next to Pull requests", { state: { category: "open", name: "In Progress" }, labels: [{ name: "design" }, { name: "web" }] })],
  }));
  render(<IssuesPage />);
  const row = (await screen.findByRole("button", { name: "Show Issues next to Pull requests" })).closest("li") as HTMLElement;
  expect(within(row).getByText("ORB-87 · Linear · opened by riley")).toBeVisible();
  expect(row.querySelector(".iss-state")).toHaveTextContent("Open · In Progress");
  expect(within(row).getByText("design")).toBeVisible();
});

it("a closed issue says Closed and the tracker's own name for how it closed", async () => {
  setIssuesApi(createIssuesMock({
    trackers: connected("azure_devops"),
    issues: [summary("azure_devops", "Platform", "1001", "Retire the old agent", { state: { category: "closed", name: "Resolved", close_reason: "completed" }, closed_at: minutesAgo(1500) })],
  }));
  render(<IssuesPage />);
  fireEvent.click(await screen.findByRole("button", { name: /^Closed/ }));
  const row = (await screen.findByRole("button", { name: "Retire the old agent" })).closest("li") as HTMLElement;
  expect(row.querySelector(".iss-state")).toHaveTextContent("Closed · Resolved");
});

it("opens a GitLab issue's page: the key, tracker and scope", async () => {
  setIssuesApi(createIssuesMock({ trackers: connected("gitlab"), issues: [summary("gitlab", "orbyn/web", "31", "Pipeline badge points at the wrong branch", { display_key: "#31" })] }));
  at("#/issues/gitlab/orbyn%2Fweb/31");
  expect(await screen.findByRole("heading", { name: "Pipeline badge points at the wrong branch" })).toBeVisible();
  expect(screen.getByText("#31 · GitLab · orbyn/web")).toBeVisible();
});

const PAGES: Array<[TrackerKind, string, string, string, string, string]> = [
  ["gitlab", "GitLab", "orbyn/web", "31", "#31", "Pipeline badge points at the wrong branch"],
  ["azure_devops", "Azure DevOps", "Platform", "1042", "1042", "Build agent runs out of disk"],
  ["forgejo", "Forgejo", "orbyn/site", "7", "#7", "Footer links 404"],
];

for (const [tracker, name, scope, key, display, title] of PAGES) {
  it(`opens a ${name} issue's page: its title, the link Open on ${name} to the tracker's own address, and the open state`, async () => {
    const issue = summary(tracker, scope, key, title, { display_key: display });
    setIssuesApi(createIssuesMock({ trackers: connected(tracker), issues: [issue] }));
    at(`#/issues/${tracker}/${encodeURIComponent(scope)}/${encodeURIComponent(key)}`);
    expect(await screen.findByRole("heading", { name: title })).toBeVisible();
    expect(screen.getByRole("link", { name: `Open on ${name}` })).toHaveAttribute("href", issue.url);
    expect(screen.getByText(`${display} · ${name} · ${scope}`)).toBeVisible();
    // The state sits in the same page line as the key, tracker and scope.
    expect(within(screen.getByText(`${display} · ${name} · ${scope}`).parentElement as HTMLElement).getByText("Open")).toBeVisible();
  });
}
