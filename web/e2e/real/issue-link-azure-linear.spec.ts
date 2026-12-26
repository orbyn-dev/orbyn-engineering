import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test, type Page } from "@playwright/test";
import { openDetails, send, settled, startProject, threadIdOf, type Service } from "./service";
import { startAzureStandIn, startLinearStandIn } from "./tracker-standin";

/**
 * F69: thread issue links for Azure DevOps and Linear, failed links refresh after a link write, and the phone bottom sheets,
 * on a real `orbynd` with `ORBYN_ISSUES=1`.
 *
 * Real: the service, `GET /api/issues/find`, `POST /api/threads/{id}/issue-links` and `.../remove`, `GET /api/issues/links`,
 * `GET /api/issues/item`, the connect routes, and the Link an issue dialog, Details card, thread header chip, issue page
 * Linked threads card, and issue header Linked threads chip.
 * Stand-in: Azure DevOps and Linear use `tracker-standin.ts` behind debug-only `ORBYN_E2E_TRACKER_ORIGIN_*` overrides with
 * in-memory credentials (`ORBYN_E2E_MEMORY_CREDENTIALS=1`). For the refresh-failure case, a `route.continue()` hook renames
 * `snapshot` in `issue_links` right before `GET /api/issues/links` reaches `orbynd`, so the service's own SQLite read returns
 * an error without mocking any browser response.
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(120_000);

const WINDOW = { width: 1500, height: 1000 };
const PHONE = { width: 420, height: 860 };

interface IssueRef {
  tracker: string;
  scope: string;
  key: string;
  display_key: string;
  title: string;
  state: { category: "open" | "closed" };
}

interface Kind {
  tracker: "azure_devops" | "linear";
  label: string;
  host?: string;
  scope: string;
  key: string;
  displayKey: string;
  title: string;
  /** What the Link an issue dialog types: numeric work item id for Azure DevOps, title words for Linear. */
  search: string;
}

const KINDS: Kind[] = [
  {
    tracker: "azure_devops",
    label: "Azure DevOps",
    host: "https://dev.azure.com",
    scope: "acme/Orbyn",
    key: "1",
    displayKey: "#1",
    title: "Crash on start",
    search: "1",
  },
  {
    tracker: "linear",
    label: "Linear",
    scope: "ENG",
    key: "ENG-1",
    displayKey: "ENG-1",
    title: "Crash on start",
    search: "Crash",
  },
];

const chip = (page: Page) => page.locator(".iss-chip-btn");
const escapeRegex = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

async function named(service: Service, id: string): Promise<string> {
  let title = "";
  await expect
    .poll(
      async () => {
        title = (await service.api<{ title: string }>("GET", `/api/threads/${id}`)).title;
        return title;
      },
      { timeout: 15_000, message: "the first message names the thread" },
    )
    .not.toBe("New thread");
  return title;
}

async function createSettledThread(page: Page, service: Service, projectId: string, prompt: string): Promise<{ id: string; title: string }> {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, prompt);
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  const title = await named(service, id);
  return { id, title };
}

for (const kind of KINDS) {
  test.describe(kind.label, () => {
    let service: Service;
    let projectId = "";
    let stop: () => Promise<void> = async () => undefined;
    const links = () => service.api<Record<string, IssueRef[]>>("GET", "/api/issues/links");
    const issuePage = `#/issues/${kind.tracker}/${encodeURIComponent(kind.scope)}/${encodeURIComponent(kind.key)}`;

    test.beforeAll(async () => {
      if (kind.tracker === "azure_devops") {
        const standIn = await startAzureStandIn();
        stop = async () => standIn.stop();
        ({ service, projectId } = await startProject({
          issues: true,
          fakeEngines: true,
          env: { ORBYN_E2E_TRACKER_ORIGIN_AZURE: standIn.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
        }));
        const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/azure_devops/connect", {
          host: kind.host,
          scope: kind.scope,
          token: standIn.token,
        });
        expect(row).toMatchObject({ tracker: "azure_devops", connected: true });
      } else {
        const standIn = await startLinearStandIn();
        stop = async () => standIn.stop();
        ({ service, projectId } = await startProject({
          issues: true,
          fakeEngines: true,
          env: { ORBYN_E2E_TRACKER_ORIGIN_LINEAR: standIn.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
        }));
        const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/linear/connect", {
          scope: kind.scope,
          token: standIn.token,
        });
        expect(row).toMatchObject({ tracker: "linear", connected: true });
      }
    });

    test.afterAll(async () => {
      await service?.stop();
      await stop();
    });

    test(`${kind.label}: the Link an issue dialog finds the issue, one write links it, the chip and the issue page show it, and Unlink removes it`, async ({ page }) => {
      await page.setViewportSize(WINDOW);
      const { id: threadId, title } = await createSettledThread(page, service, projectId, "start on the crash issue");
      const written = (suffix: string) => (response: { request(): { method(): string }; url(): string }) =>
        response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${threadId}/issue-links${suffix}`;

      try {
        expect((await links())[threadId] ?? []).toEqual([]);
        const found = await service.api<IssueRef[]>("GET", `/api/issues/find?q=${encodeURIComponent(kind.search)}`);
        expect(found.some((issue) => issue.tracker === kind.tracker && issue.scope === kind.scope && issue.key === kind.key)).toBe(true);

        const card = await openDetails(page);
        await expect(card.getByText("None linked")).toBeVisible();
        await card.getByRole("button", { name: "Link an issue…" }).click();
        const dialog = page.getByRole("dialog", { name: "Link an issue" });
        await expect(dialog).toBeVisible();
        await dialog.getByLabel("Search issues").fill(kind.search);
        const option = dialog.getByRole("option", { name: new RegExp(`${escapeRegex(kind.displayKey)} ${escapeRegex(kind.title)}`) });
        await expect(option).toBeVisible();
        await expect(option).toContainText(`${kind.label} · ${kind.scope}`);
        await option.click();

        let posts = 0;
        page.on("request", (request) => {
          if (request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${threadId}/issue-links`) posts += 1;
        });
        const answered = page.waitForResponse(written(""));
        await dialog.getByRole("button", { name: "Link", exact: true }).click();
        expect((await answered).status()).toBe(204);
        await expect(dialog).toBeHidden();
        expect(posts).toBe(1);

        const byThread = await links();
        expect(byThread[threadId]).toHaveLength(1);
        expect(byThread[threadId]![0]).toMatchObject({
          tracker: kind.tracker,
          scope: kind.scope,
          key: kind.key,
          display_key: kind.displayKey,
          title: kind.title,
          state: { category: "open" },
        });

        const row = card.getByRole("button", { name: `${kind.displayKey} ${kind.title}` });
        await expect(row).toBeVisible();
        await expect(row).toContainText(`${kind.label} · ${kind.displayKey}`);
        await expect(card.getByRole("button", { name: `Unlink ${kind.displayKey}` })).toBeVisible();
        await expect(chip(page)).toHaveAttribute("aria-label", "Issues");
        await expect(chip(page)).toContainText(kind.displayKey);
        await expect(page.getByRole("img", { name: `Issue ${kind.displayKey}, open` })).toBeVisible();

        await page.goto(`${service.page}${issuePage}`);
        await expect(page.getByRole("heading", { name: kind.title, exact: true })).toBeVisible();
        await expect(page.locator(".page-sub")).toContainText(`${kind.displayKey} · ${kind.label} · ${kind.scope}`);
        const linked = page.getByRole("group", { name: "Linked threads" });
        await expect(linked.locator(`a[href="#/threads/${threadId}"]`)).toBeVisible();
        await expect(linked).toContainText(title);

        await page.goto(`${service.page}#/threads/${threadId}`);
        const details = await openDetails(page);
        const removed = page.waitForResponse(written("/remove"));
        await details.getByRole("button", { name: `Unlink ${kind.displayKey}` }).click();
        expect((await removed).status()).toBe(204);
        await expect(details.getByText("None linked")).toBeVisible();
        await expect(chip(page)).toHaveCount(0);
        expect((await links())[threadId] ?? []).toEqual([]);

        await page.goto(`${service.page}${issuePage}`);
        await expect(page.getByRole("group", { name: "Linked threads" })).toContainText("No thread is linked to this issue yet.");
        await expect(page.getByRole("heading", { name: kind.title, exact: true })).toBeVisible();
      } finally {
        for (const ref of (await links())[threadId] ?? []) {
          await service.api("POST", `/api/threads/${threadId}/issue-links/remove`, { tracker: ref.tracker, scope: ref.scope, key: ref.key });
        }
      }
    });
  });
}

test.describe("Linked threads refresh failure and phone bottom sheets", () => {
  let service: Service;
  let projectId = "";
  let stop: () => Promise<void> = async () => undefined;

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
    const linear = await startLinearStandIn();
    stop = async () => linear.stop();
    ({ service, projectId } = await startProject({
      issues: true,
      fakeEngines: true,
      env: { ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
    }));
    const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/linear/connect", {
      scope: "ENG",
      token: linear.token,
    });
    expect(row).toMatchObject({ tracker: "linear", connected: true });
  });

  test.afterAll(async () => {
    await service?.stop();
    await stop();
  });

  test("failed re-read after a link write keeps the known row, warns that the list may be out of date, and Retry refreshes without repeating the write", async ({ page }) => {
    await page.setViewportSize(WINDOW);
    const first = await createSettledThread(page, service, projectId, "first thread for crash issue");
    const second = await createSettledThread(page, service, projectId, "second thread for crash issue");
    await service.api("POST", `/api/threads/${first.id}/issue-links`, { tracker: "linear", scope: "ENG", key: "ENG-1" });

    let broken = false;
    try {
      // Compare the standalone header's detail read with the card's links read.
      // At 1024px and up the embedded issue rail replaces the chip with Start a thread.
      await page.setViewportSize({ width: 980, height: WINDOW.height });
      await page.goto(`${service.page}#/issues/linear/ENG/ENG-1`);
      await expect(page.getByRole("heading", { name: "Crash on start", exact: true })).toBeVisible({ timeout: 30_000 });
      const card = page.getByRole("group", { name: "Linked threads" });
      await expect(card.locator(`a[href="#/threads/${first.id}"]`)).toBeVisible();
      await expect(page.getByRole("button", { name: "Linked threads", exact: true })).toContainText("Linked from 1 thread");

      await card.getByRole("button", { name: "Link to a thread…" }).click();
      const dialog = page.getByRole("dialog", { name: "Link a thread" });
      await expect(dialog).toBeVisible();
      await dialog.getByRole("combobox", { name: "Search threads" }).fill(second.title);
      await dialog.getByRole("option", { name: new RegExp(escapeRegex(second.title)) }).first().click();

      let breakNextLinksRead = true;
      await page.route("**/api/issues/links", async (route) => {
        if (breakNextLinksRead && route.request().method() === "GET") {
          breakNextLinksRead = false;
          column("snapshot", "snapshot_unreadable");
          broken = true;
        }
        await route.continue();
      });

      const linkedWrite = page.waitForResponse(
        (response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${second.id}/issue-links`,
      );
      const failedRefresh = page.waitForResponse(
        (response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues/links",
      );
      await dialog.getByRole("button", { name: "Link", exact: true }).click();
      expect((await linkedWrite).status()).toBe(204);
      expect((await failedRefresh).status()).toBeGreaterThanOrEqual(500);
      await expect(dialog).toBeHidden();

      await expect(page.getByRole("button", { name: "Linked threads", exact: true })).toContainText("Linked from 2 threads");
      await expect(card.locator(`a[href="#/threads/${first.id}"]`)).toBeVisible();
      await expect(card.locator(`a[href="#/threads/${second.id}"]`)).toHaveCount(0);
      const notice = card.getByRole("alert");
      await expect(notice).toContainText("Couldn’t refresh the linked threads. The list may be out of date.");

      column("snapshot_unreadable", "snapshot");
      broken = false;

      let extraLinkPosts = 0;
      page.on("request", (request) => {
        if (request.method() === "POST" && new URL(request.url()).pathname.endsWith("/issue-links")) extraLinkPosts += 1;
      });
      const retried = page.waitForResponse(
        (response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues/links",
      );
      await notice.getByRole("button", { name: "Retry", exact: true }).click();
      expect((await retried).status()).toBe(200);
      await expect(card.locator(`a[href="#/threads/${first.id}"]`)).toBeVisible();
      await expect(card.locator(`a[href="#/threads/${second.id}"]`)).toBeVisible();
      await expect(card.getByRole("alert")).toHaveCount(0);
      expect(extraLinkPosts).toBe(0);
    } finally {
      await page.unroute("**/api/issues/links").catch(() => undefined);
      if (broken) column("snapshot_unreadable", "snapshot");
      for (const id of [first.id, second.id]) {
        await service.api("POST", `/api/threads/${id}/issue-links/remove`, { tracker: "linear", scope: "ENG", key: "ENG-1" });
      }
    }
  });

  test("both the thread Issues chip and the issue page Linked threads chip open as phone bottom sheets", async ({ page }) => {
    await page.setViewportSize(WINDOW);
    const thread = await createSettledThread(page, service, projectId, "phone sheet thread for crash issue");
    await service.api("POST", `/api/threads/${thread.id}/issue-links`, { tracker: "linear", scope: "ENG", key: "ENG-1" });

    try {
      await page.setViewportSize(PHONE);
      await page.goto(`${service.page}#/threads/${thread.id}`);
      await expect(chip(page)).toContainText("ENG-1");
      await chip(page).click();
      const issueSheet = page.getByRole("dialog", { name: "Issues" });
      await expect(issueSheet).toBeVisible();
      expect(await issueSheet.evaluate((element) => element.className)).toContain("pulls-sheet");
      await expect(issueSheet.getByRole("button", { name: "ENG-1 Crash on start" })).toBeVisible();
      await issueSheet.getByRole("button", { name: "Close" }).click();
      await expect(issueSheet).toBeHidden();

      await page.goto(`${service.page}#/issues/linear/ENG/ENG-1`);
      await expect(page.getByRole("heading", { name: "Crash on start", exact: true })).toBeVisible({ timeout: 30_000 });
      const linkedChip = page.getByRole("button", { name: "Linked threads", exact: true });
      await expect(linkedChip).toContainText("Linked from 1 thread");
      await linkedChip.click();
      const threadSheet = page.getByRole("dialog", { name: "Linked threads" });
      await expect(threadSheet).toBeVisible();
      expect(await threadSheet.evaluate((element) => element.className)).toContain("pulls-sheet");
      const link = threadSheet.locator(`a[href="#/threads/${thread.id}"]`);
      await expect(link).toBeVisible();
      await expect(link).toContainText(thread.title);
      await threadSheet.getByRole("button", { name: "Close" }).click();
      await expect(threadSheet).toBeHidden();

      await linkedChip.click();
      await expect(threadSheet).toBeVisible();
      await link.click();
      await expect(page).toHaveURL(new RegExp(`#/threads/${escapeRegex(thread.id)}$`));
    } finally {
      await service.api("POST", `/api/threads/${thread.id}/issue-links/remove`, { tracker: "linear", scope: "ENG", key: "ENG-1" });
    }
  });
});
