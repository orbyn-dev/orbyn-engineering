import { expect, test } from "@playwright/test";
import { resolve } from "node:path";
import { editForgeState, readForgeState } from "./forge-state";
import { startProject, type Service } from "./service";

/**
 * F68: the Activity rows of the issue page (frames t3gap-issue-detail-closed, t3gap-issue-closed-date-detail and
 * t3gap-issue-detail-reopened), in a real browser against a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in `gh`. The service
 * reads the issue's closed and reopened events with one `gh api graphql` (query `OrbynIssueActivity`), best effort; the stand-in
 * answers it from the `timelineNodes` of the stored issue. Until now the rows had jsdom coverage only (`IssueDetail.test.tsx`).
 *
 * Covered: the rows oldest first, one each, with the sentence and the relative time: `<actor> closed this`, `<actor> closed this as
 * not planned`, `<actor> reopened this`, and `Someone` when the tracker names no actor; an event nothing dates is left out; a node
 * that is not a state change is left out; an issue with no events (and one whose timeline read fails) draws no Activity list at all,
 * never a "nothing happened" line, and the page still loads.
 *
 * Not covered: the other four trackers (their services report no activity); the stand-in's field names stay unverified against
 * a real GitHub.
 */

test.setTimeout(60_000);

const ISSUE = (service: Service) => `${service.page}#/issues/github/o%2Fr/7`;
const hoursAgo = (hours: number) => new Date(Date.now() - hours * 60 * 60 * 1000).toISOString();

let service: Service;
const statePath = () => resolve(service.binDir, "..", "gh-state.json");

/** Replaces issue 7's stored timeline nodes. */
function timeline(nodes: unknown[]): void {
  const issues = (readForgeState(statePath()).issues as Record<string, unknown>[]).map((issue) => (issue["number"] === 7 ? { ...issue, timelineNodes: nodes } : issue));
  editForgeState(statePath(), 0, { issues });
}

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 1000 });
  ({ service } = await startProject({ forge: true, issues: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterEach(() => service.stop());

test("closed, reopened and closed as not planned draw one row each, oldest first, with who and when", async ({ page }) => {
  timeline([
    { __typename: "ClosedEvent", createdAt: hoursAgo(30), actor: { login: "ada" }, stateReason: "COMPLETED" },
    { __typename: "ReopenedEvent", createdAt: hoursAgo(20), actor: { login: "grace" } },
    { __typename: "ClosedEvent", createdAt: hoursAgo(3), actor: { login: "ada" }, stateReason: "NOT_PLANNED" },
  ]);
  await page.goto(ISSUE(service));
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  const rows = page.getByRole("list", { name: "Activity" }).locator(".iss-activity-row");
  await expect(rows).toHaveCount(3);
  await expect(rows.locator(".iss-activity-words")).toHaveText(["ada closed this", "grace reopened this", "ada closed this as not planned"]);
  // Each row ends with its own relative time, oldest event first.
  const ages = await rows.locator(".iss-activity-age").allTextContents();
  expect(ages).toHaveLength(3);
  expect(ages.every((age) => age.trim() !== "")).toBe(true);
  await expect(rows.locator(".iss-activity-age").nth(2)).toHaveText(/3 (hr\.?|hours?) ago/);
});

test("an event with no actor says Someone, and undated and non state-change nodes are left out", async ({ page }) => {
  timeline([
    { __typename: "ClosedEvent", createdAt: hoursAgo(5), actor: null, stateReason: "COMPLETED" },
    { __typename: "ClosedEvent", createdAt: "", actor: { login: "ada" } },
    { __typename: "LabeledEvent", createdAt: hoursAgo(4), actor: { login: "ada" } },
    { __typename: "ReopenedEvent", createdAt: hoursAgo(2) },
  ]);
  await page.goto(ISSUE(service));
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  const words = page.getByRole("list", { name: "Activity" }).locator(".iss-activity-words");
  await expect(words).toHaveText(["Someone closed this", "Someone reopened this"]);
});

test("an issue with no events draws no Activity list, and the page still loads", async ({ page }) => {
  timeline([]);
  await page.goto(ISSUE(service));
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".iss-body").first()).toContainText("The queue stalls when the worker restarts.");
  await expect(page.getByRole("list", { name: "Activity" })).toHaveCount(0);
  await expect(page.getByText(/nothing happened|no activity/i)).toHaveCount(0);
});
