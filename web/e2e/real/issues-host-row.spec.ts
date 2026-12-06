import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { startGitLabStandIn, type GitLabStandIn } from "./gitlab-standin";

/**
 * F68: the Host row of the issue page's Facts card, in a real browser against a real `orbynd` with `ORBYN_ISSUES=1`, the GitLab
 * stand-in (`gitlab-standin.ts`) and a stand-in `gh`. The Facts draw `Host` from the host the service reports for the tracker's
 * connection (`TrackerRow.host`), as text and only when there is one, between Tracker and Author. Nothing is mocked in the browser.
 *
 * The expected text is read from the service's own `GET /api/issues/trackers` answer, never assumed: GitLab reports the host it was
 * connected with, and the page must show exactly that; a tracker whose row reports no host must draw no Host row at all.
 * The Host row has had jsdom coverage only (a GitHub row and a Linear row); this is the first run against a real service.
 *
 * Not covered: Azure DevOps, Forgejo and Linear need a real account or their own stand-ins (their issue pages are in the
 * `*-issue-page.spec.ts` files, which do not look at the Host row).
 */

test.setTimeout(90_000);

const HOST = "https://gitlab.example.test";
const SCOPE = "acme/widgets";
const WINDOW = { width: 1500, height: 1000 };

let gitlab: GitLabStandIn;
let service: Service;

interface Row { tracker: string; connected: boolean; host?: string | null }

test.beforeAll(async () => {
  gitlab = await startGitLabStandIn({
    scope: SCOPE,
    issues: [{ iid: 1, title: "Host row issue", description: "Body.", state: "opened", labels: [], assignees: [], author: "grace" }],
  });
  ({ service } = await startProject({
    forge: true,
    issues: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_GITLAB: gitlab.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  try {
    execFileSync("git", ["-C", service.repo, "remote", "add", "origin", `${HOST}/${SCOPE}.git`], { stdio: "ignore" });
  } catch {
    execFileSync("git", ["-C", service.repo, "remote", "set-url", "origin", `${HOST}/${SCOPE}.git`]);
  }
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  await service.api("POST", "/api/issues/trackers/gitlab/connect", { host: HOST, token: gitlab.token, scope: SCOPE });
});
test.afterAll(async () => {
  await service?.stop();
  await gitlab?.stop();
});
test.beforeEach(({ page }) => page.setViewportSize(WINDOW));

/** The labels of the Facts card's `<dt>` rows, in the order drawn. */
const factLabels = (page: import("@playwright/test").Page) => page.getByRole("group", { name: "Facts" }).locator("dt").allTextContents();

test("a tracker that reports a host shows it as a Host row between Tracker and Author", async ({ page }) => {
  const rows = await service.api<Row[]>("GET", "/api/issues/trackers");
  const reported = rows.find((row) => row.tracker === "gitlab")?.host;
  expect(reported, "the service reports a host for the GitLab connection").toBeTruthy();

  await page.goto(`${service.page}#/issues/gitlab/${encodeURIComponent(SCOPE)}/1`);
  await expect(page.getByRole("heading", { name: "Host row issue", exact: true })).toBeVisible({ timeout: 30_000 });
  const facts = page.getByRole("group", { name: "Facts" });
  await expect(facts.locator("dt", { hasText: /^Host$/ })).toHaveCount(1);
  await expect(facts.locator("dt", { hasText: /^Host$/ }).locator("xpath=following-sibling::dd[1]")).toHaveText(reported as string);
  const labels = await factLabels(page);
  expect(labels.indexOf("Host")).toBe(labels.indexOf("Tracker") + 1);
  expect(labels.indexOf("Author")).toBe(labels.indexOf("Host") + 1);
});

test("a tracker whose row reports no host draws no Host row", async ({ page }) => {
  const rows = await service.api<Row[]>("GET", "/api/issues/trackers");
  const github = rows.find((row) => row.tracker === "github");
  expect(github?.connected).toBe(true);
  test.skip(Boolean(github?.host), "this service reports a host for GitHub, so there is no host-less row to look at");

  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  const labels = await factLabels(page);
  expect(labels).toContain("Tracker");
  expect(labels).not.toContain("Host");
  expect(labels.indexOf("Author")).toBe(labels.indexOf("Tracker") + 1);
});
