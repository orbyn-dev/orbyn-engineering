import { expect, test, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * K59: the Welcome page's Issue trackers section against a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in `gh`. The
 * section lists the five trackers with the state the service reports: GitHub through the person's own gh sign-in (the
 * stand-in on the fixture PATH), and the four token trackers not connected. Add token… goes to Settings › Source control,
 * where the one token dialog lives; the Welcome page itself never draws a token field. A service started without Issues
 * (the default here) answers 404 for its trackers and the section is not drawn at all.
 *
 * Not covered, and why: test 3 (a row reading Saved) needs one of the four token trackers connected through the real
 * Person route, and that route writes the token to the OS keychain before it stores the connection. This fixture has no
 * keychain token (and the Linux boxes this runs on have no keychain backend), so the row cannot honestly reach Saved. The
 * GitHub connect route that issue-trackers.spec.ts test 3 uses takes no token, but its row always reads Signed in, never
 * Saved. Nothing is faked.
 */

test.setTimeout(90_000);

const WINDOW = { width: 1500, height: 1000 };

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ forge: true, issues: true }));
});
test.afterAll(() => service.stop());
test.beforeEach(async ({ page }) => {
  await page.setViewportSize(WINDOW);
});

const trackerList = (page: Page) => page.getByRole("list", { name: "Issue trackers" });
const trackerRow = (page: Page, name: string) => trackerList(page).getByRole("listitem").filter({ hasText: name });

test("the section lists the five trackers with the service's state and never asks for a token", async ({ page }) => {
  await page.goto(`${service.page}#/welcome`);
  await expect(page.getByRole("heading", { name: "Welcome to Orbyn Engineering", level: 1 })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("heading", { name: /Issue trackers/ })).toBeVisible();
  const list = trackerList(page);
  await expect(list).toBeVisible();
  const rows = list.getByRole("listitem");
  await expect(rows).toHaveCount(5);
  // The labels the component draws, in the design's order.
  await expect(rows.locator("b")).toHaveText(["GitHub", "GitLab", "Azure DevOps", "Forgejo", "Linear"]);

  // GitHub is connected through the stand-in gh, with no connection of its own and no button.
  const github = trackerRow(page, "GitHub");
  await expect(github).toContainText("Signed in");
  await expect(github).toContainText("Uses the gh sign-in on this computer");
  await expect(github.getByRole("button")).toHaveCount(0);

  // The four token trackers are not connected, and each offers exactly the way to add a token.
  for (const name of ["GitLab", "Azure DevOps", "Forgejo", "Linear"]) {
    const row = trackerRow(page, name);
    await expect(row).toContainText("Not connected");
    // The control's accessible name is its aria-label; its text is Add token….
    await expect(row.getByRole("button", { name: `Add a token for ${name}` })).toBeVisible();
  }
  await expect(list.getByRole("button", { name: /^Replace/ })).toHaveCount(0);

  // The section describes credentials; the page never draws the one field that takes a token.
  await expect(page.locator('input[type="password"]')).toHaveCount(0);
  await expect(page.getByRole("textbox", { name: "API token" })).toHaveCount(0);
  await expect(page.getByText("Host and API tokens are kept in your keychain.")).toBeVisible();
});

test("Add token… on a not-connected tracker goes to Settings › Source control with no token dialog", async ({ page }) => {
  await page.goto(`${service.page}#/welcome`);
  const list = trackerList(page);
  await expect(list).toBeVisible({ timeout: 30_000 });
  const forgejo = trackerRow(page, "Forgejo");
  await expect(forgejo).toContainText("Not connected");
  await forgejo.getByRole("button", { name: "Add a token for Forgejo" }).click();

  // The button is navigation only: the one token dialog lives in Settings, and it is not opened on the way there.
  await expect(page).toHaveURL(/#\/settings\/source-control\?tab=forges$/);
  await expect(page.getByRole("tab", { name: "Forges & Accounts" })).toHaveAttribute("aria-selected", "true", { timeout: 30_000 });
  await expect(page.getByText("Issue trackers", { exact: false }).first()).toBeVisible({ timeout: 30_000 });
  const trackers = page.getByRole("table", { name: "Issue trackers" });
  await expect(trackers).toBeVisible();
  await expect(trackers.getByRole("row").filter({ hasText: "Forgejo" })).toContainText("Not connected");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator('input[type="password"]')).toHaveCount(0);
});

test("a service without Issues draws no Issue trackers section", async ({ page }) => {
  const plain = await startProject({ fakeEngines: true, issues: false });
  try {
    const asked = page.waitForResponse((response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/issues/trackers");
    await page.goto(`${plain.service.page}#/welcome`);
    // The page asked, the service answered 404 for its beta routes, and nothing was drawn.
    expect((await asked).status()).toBe(404);
    await expect(page.getByRole("heading", { name: "Welcome to Orbyn Engineering", level: 1 })).toBeVisible({ timeout: 30_000 });
    await expect(page.getByRole("heading", { name: /Issue trackers/ })).toHaveCount(0);
    await expect(trackerList(page)).toHaveCount(0);
    await expect(page.getByText("Host and API tokens are kept in your keychain.")).toHaveCount(0);
  } finally {
    await plain.service.stop();
  }
});
