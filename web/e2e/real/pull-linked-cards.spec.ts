import { expect, test, type Page } from "@playwright/test";
import { startProject, type PullFixture, type Service } from "./service";

/**
 * R12: the pull request Summary's Linked threads and Change breakdown cards in a real browser against the real service and the
 * stand-in forge. The breakdown counts files by kind. The tab bar shows line totals once. The
 * Linked threads card lists the threads that linked the pull request (none, then one), and a row opens that thread.
 */

const fixtures: PullFixture[] = [
  {
    number: 1,
    title: "Cards pull",
    createdAt: "2026-08-01T00:00:00Z",
    headRefName: "feat-cards",
    baseRefName: "main",
    author: { login: "ada" },
    files: [
      { filename: "src/a.ts", status: "modified", additions: 2, deletions: 1, patch: "@@ -1,2 +1,3 @@\n keep\n-old\n+new\n+more" },
      { filename: "src/b.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+b" },
    ],
  },
];

let service: Service;
let projectId = "";
const detail = (page: Page) => page.getByRole("article", { name: "Cards pull" });

test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true, forge: fixtures })); });
test.afterAll(() => service.stop());

test("Checks and Merge stay put while linked threads load and resolve empty", async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1500, height: 1000 });
  const target = (url: URL) => url.pathname === `/api/projects/${projectId}/pulls/1/linked-threads`;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  let held = false;
  await page.route(target, async (route) => {
    held = true;
    await gate;
    await route.continue();
  });
  // A locator wait can outlast the skeleton delay. Sample from the first frame with both cards.
  type Positions = { linked: number; checks: number; merge: number };
  type Frames = Partial<Record<"first" | "loading" | "empty", Positions>>;
  await page.addInitScript(() => {
    const frames: Frames = {};
    Object.assign(window, { linkedFrames: frames });
    const sample = () => {
      const side = document.querySelector("article.pull-page .pull-side");
      const linked = side?.querySelector(".pull-linked");
      const checks = side?.querySelector(".pull-checks-card");
      const merge = side?.querySelector(".pull-merge");
      if (linked && checks && merge) {
        const stage = linked.querySelector(".muted") ? "empty" : linked.querySelector(".pull-linked-skel span") ? "loading" : "first";
        frames[stage] ??= {
          linked: linked.getBoundingClientRect().y,
          checks: checks.getBoundingClientRect().y,
          merge: merge.getBoundingClientRect().y,
        };
      }
      if (!frames.empty) requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
  });
  const linked = detail(page).locator(".pull-linked");
  const empty = linked.getByText("No thread is linked to this pull request.");
  try {
    await page.goto(`${service.page}#/pulls/${projectId}/1`);
    await expect(linked.getByLabel("Loading linked threads")).toBeVisible();
    expect(held).toBe(true);
    await expect(empty).toHaveCount(0);
    await expect(linked.locator(".pull-linked-row")).toHaveCount(0);
    await page.waitForFunction(() => (window as unknown as { linkedFrames: Frames }).linkedFrames.loading);
    const response = page.waitForResponse((res) => target(new URL(res.url())));
    release();
    const reply = await response;
    expect(reply.status()).toBe(200);
    expect(await reply.json()).toEqual([]);
    await expect(empty).toBeVisible();
    await page.waitForFunction(() => (window as unknown as { linkedFrames: Frames }).linkedFrames.empty);
    const frames = await page.evaluate(() => (window as unknown as { linkedFrames: Frames }).linkedFrames);
    expect(Object.keys(frames)).toEqual(["first", "loading", "empty"]);
    for (const item of ["linked", "checks", "merge"] as const) {
      const positions = Object.values(frames).map((frame) => frame[item]);
      expect(Math.max(...positions) - Math.min(...positions), item).toBeLessThanOrEqual(1);
    }
  } finally {
    release();
  }
});

test("the Summary draws the change breakdown and the threads that linked the pull request", async ({ page }) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1500, height: 1000 });
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("option", { name: /Cards pull/ }).click();
  const article = detail(page);
  await expect(article).toBeVisible({ timeout: 30_000 });

  const breakdown = article.locator(".pull-breakdown");
  await expect(breakdown).toContainText("Change breakdown", { timeout: 30_000 });
  await expect(breakdown).toContainText("2 files");
  await expect(article.locator(".pull-tab-add")).toHaveText("+3");
  await expect(article.locator(".pull-tab-del")).toHaveText("−1");
  await expect(breakdown.locator(".pull-num")).toHaveCount(0);
  await expect(breakdown.locator(".pull-breakdown-kinds > div").filter({ hasText: "Added" }).locator("b")).toHaveText("1");
  await expect(breakdown.locator(".pull-breakdown-kinds > div").filter({ hasText: "Modified" }).locator("b")).toHaveText("1");
  await expect(breakdown.locator(".pull-breakdown-kinds > div").filter({ hasText: "Deleted" }).locator("b")).toHaveText("0");

  // Nothing links it yet.
  const linked = article.locator(".pull-linked");
  await expect(linked).toContainText("No thread is linked to this pull request.");

  // A thread links it; the card lists that thread, and its row opens it.
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Works on the cards" });
  await service.api("POST", `/api/threads/${thread.id}/pulls`, { number: 1 });
  await page.reload();
  await expect(detail(page)).toBeVisible({ timeout: 30_000 });
  await expect(detail(page).locator(".pull-linked")).toContainText("Linked threads · 1", { timeout: 30_000 });
  await detail(page).locator(".pull-linked-row").filter({ hasText: "Works on the cards" }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${thread.id}`));

  // Returning to the pull request and archiving the linked thread removes it from the card and offers Undo.
  await page.goto(`${service.page}#/pulls/${projectId}/1`);
  await expect(detail(page).locator(".pull-linked")).toContainText("Linked threads · 1", { timeout: 30_000 });
  await detail(page).locator(".pull-linked").getByRole("button", { name: "Archive thread" }).click();
  await expect(detail(page).locator(".pull-linked")).toContainText("No thread is linked to this pull request.");
  await expect(page.getByText("Thread archived")).toBeVisible();
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(detail(page).locator(".pull-linked")).toContainText("Linked threads · 1", { timeout: 30_000 });
  await detail(page).locator(".pull-linked").getByRole("button", { name: "Archive thread" }).click();
  await expect(detail(page).locator(".pull-linked")).toContainText("No thread is linked to this pull request.");
  await page.reload();
  await expect(detail(page).locator(".pull-linked")).toContainText("No thread is linked to this pull request.", { timeout: 30_000 });
});
