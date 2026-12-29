import { expect, test } from "@playwright/test";
import { resolve } from "node:path";
import { editForgeState, readForgeState } from "./forge-state";
import { frameEvidence } from "./frame-evidence";
import { startProject, type Service } from "./service";

/**
 * A closed issue's page (frame t3gap-issue-detail-closed) against a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in `gh`. The stored issue
 * is closed in the stand-in's state file, as a tracker would hold it: state CLOSED, reason NOT_PLANNED, closed three hours ago. The page reads
 * it through the real `GET /api/issues/item`.
 *
 * Covered: the Facts card has a Closed row with the time ("3 hr. ago", short relative form), the state button reads "State: Closed as not planned",
 * the header line under the title holds the state word and "closed 3 hr. ago", and the list row carries "· closed 3 hr. ago"; a closed
 * issue with no close date draws no Closed row and no close time in the header, and its list row in the Closed list has the state and no close line. Not covered: the other trackers' closed states, the glyph's pixels (only its button name), a close date in
 * another time zone.
 */

test.setTimeout(60_000);

const THREE_HOURS = 3 * 60 * 60 * 1000;
const ISSUE = (service: Service) => `${service.page}#/issues/github/o%2Fr/7`;
const AGO = /closed 3 (hr\.?|hours?) ago/;

let service: Service;
const statePath = () => resolve(service.binDir, "..", "gh-state.json");

/** Closes issue 7 in the stand-in's state file. */
function closeStored(closedAt: string): void {
  const issues = (readForgeState(statePath()).issues as Record<string, unknown>[]).map((issue) =>
    issue["number"] === 7 ? { ...issue, state: "CLOSED", stateReason: "NOT_PLANNED", closedAt } : issue);
  editForgeState(statePath(), 0, { issues });
}

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 1000 });
  ({ service } = await startProject({ forge: true, issues: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterEach(() => service.stop());

test("a closed issue shows when it was closed in the Facts card and the list, and how in the state button and header", async ({ page }) => {
  closeStored(new Date(Date.now() - THREE_HOURS).toISOString());
  const stored = await service.api<{ state: { category: string; name: string; close_reason?: string | null }; closed_at?: string | null }>("GET", "/api/issues/item?tracker=github&scope=o%2Fr&key=7");
  expect(stored.state).toMatchObject({ category: "closed", name: "Closed as not planned", close_reason: "not_planned" });
  expect(stored.closed_at).toBeTruthy();

  await page.goto(ISSUE(service));
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("button", { name: "State: Closed as not planned" })).toBeVisible();
  const facts = page.getByRole("group", { name: "Facts" });
  await expect(facts.locator("dt", { hasText: "Closed" })).toHaveCount(1);
  await expect(facts.locator("dd").filter({ hasText: /3 (hr\.?|hours?) ago/ })).toHaveCount(1);
  // The header line under the title holds the tracker, the scope, the state word with its glyph and, for a closed issue with a date, when it closed.
  const header = page.locator(".page-sub");
  await expect(header).toContainText("#7 · GitHub · o/r");
  await expect(header).toContainText("Closed as not planned");
  await expect(header).toContainText(AGO);
  await frameEvidence(page, "t3gap-issue-detail-closed");

  await page.goto(`${service.page}#/issues`);
  await page.getByRole("group", { name: "State", exact: true }).getByRole("button", { name: "Closed 2", exact: true }).click();
  await expect(page.locator(".iss-rows > li").filter({ hasText: "Retry the queue" }).locator(".iss-sub")).toHaveText(new RegExp(`· ${AGO.source}`));
});

test("a closed issue with no close date draws no closed line and no Closed row", async ({ page }) => {
  closeStored("");
  await page.goto(ISSUE(service));
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("button", { name: "State: Closed as not planned" })).toBeVisible();
  await expect(page.getByRole("group", { name: "Facts" }).locator("dt", { hasText: "Closed" })).toHaveCount(0);
  await expect(page.locator(".page-sub")).not.toContainText(/ ago/);
  // The list row of the same issue is in the Closed list, with its state and no close line.
  await page.goto(`${service.page}#/issues`);
  await page.getByRole("group", { name: "State", exact: true }).getByRole("button", { name: "Closed 2", exact: true }).click();
  const row = page.locator(".iss-rows > li").filter({ hasText: "Retry the queue" });
  await expect(row).toHaveCount(1);
  await expect(row.locator(".iss-state")).toHaveText("Closed as not planned");
  await expect(row.locator(".iss-sub")).not.toContainText("closed");
});
