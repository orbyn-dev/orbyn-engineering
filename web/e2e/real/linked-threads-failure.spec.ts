import { expect, test } from "@playwright/test";
import { DatabaseSync } from "node:sqlite";
import { join } from "node:path";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

/**
 * F69: the issue page's Linked threads card when the thread links cannot be read, on a real `orbynd` with `ORBYN_ISSUES=1`
 * and the stand-in `gh`. No browser route is mocked: the service's own `GET /api/issues/links` really answers an error,
 * because the test renames the `snapshot` column of the service's `issue_links` table in its SQLite file, which the links
 * read selects. The issue's own read (`GET /api/issues/item`) lists its linked threads from other columns, so the page and
 * its facts still load. The column is renamed back before Retry, so Retry is the page's real second read. This is direct
 * damage to the service's store from outside (the same kind of failure the Crew dashboard's "could not be read" state
 * stands for), not a product route; the exact status and body the service sends are asserted as observed.
 */

test.setTimeout(90_000);

let service: Service;
let projectId = "";
let threadId = "";

const column = (from: string, to: string) => {
  const db = new DatabaseSync(join(service.dataDir, "orbyn.sqlite3"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    db.exec(`ALTER TABLE issue_links RENAME COLUMN ${from} TO ${to}`);
  } finally {
    db.close();
  }
};

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ forge: true, issues: true, fakeEngines: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterAll(() => service.stop());

test("a failing links read says so in the Linked threads card, and Retry reads it again", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 1000 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "start on the retry issue");
  await expect(page).toHaveURL(/#\/threads\//);
  threadId = threadIdOf(page);
  await settled(service, threadId);
  await service.api("POST", `/api/threads/${threadId}/issue-links`, { tracker: "github", scope: "o/r", key: "7" });
  expect((await service.api<Record<string, { key: string }[]>>("GET", "/api/issues/links"))[threadId]!.map((ref) => ref.key)).toEqual(["7"]);

  column("snapshot", "snapshot_unreadable");
  let broken = true;
  try {
    const failedRead = page.waitForResponse((response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues/links");
    await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
    const answer = await failedRead;
    expect(answer.status()).toBeGreaterThanOrEqual(500);
    await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
    const card = page.getByRole("group", { name: "Linked threads" });
    const notice = card.getByRole("alert");
    await expect(notice).toContainText("Couldn’t read the linked threads. Nothing changed.");
    await expect(card).not.toContainText("No thread is linked to this issue yet.");
    await expect(card.locator(`a[href="#/threads/${threadId}"]`)).toHaveCount(0);
    // The failure is the card's own: the issue's facts stay, and the card keeps its two ways to start or link a thread.
    await expect(card.getByRole("button", { name: "Start a thread from this issue" })).toBeVisible();
    await expect(card.getByRole("button", { name: "Link to a thread…" })).toBeVisible();

    // Retry while the read still fails is a real second failing request, and the notice stays.
    const again = page.waitForResponse((response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues/links");
    await notice.getByRole("button", { name: "Retry", exact: true }).click();
    expect((await again).status()).toBeGreaterThanOrEqual(500);
    await expect(card.getByRole("alert")).toContainText("Couldn’t read the linked threads.");

    // The store reads again; Retry is the page's own read, and the thread appears without a reload.
    column("snapshot_unreadable", "snapshot");
    broken = false;
    const retried = page.waitForResponse((response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues/links");
    await card.getByRole("alert").getByRole("button", { name: "Retry", exact: true }).click();
    expect((await retried).status()).toBe(200);
    await expect(card.locator(`a[href="#/threads/${threadId}"]`)).toBeVisible();
    await expect(card.getByRole("alert")).toHaveCount(0);
  } finally {
    if (broken) column("snapshot_unreadable", "snapshot");
    await service.api("POST", `/api/threads/${threadId}/issue-links/remove`, { tracker: "github", scope: "o/r", key: "7" });
  }
});
