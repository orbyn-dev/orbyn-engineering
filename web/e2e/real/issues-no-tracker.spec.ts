import { expect, test } from "@playwright/test";
import type { TrackerRow } from "../../src/generated/TrackerRow";
import { startProject } from "./service";

/**
 * F68: the Issues page when the service has no tracker to read, in a real browser against a real `orbynd`. Only GitHub CLI discovery
 * is normalized when the runner has `gh` installed. Two states the page draws before any list exists:
 *
 * - The Issues flag is off (`ORBYN_ISSUES=0`): `GET /api/issues/trackers` answers 404, the client reads that as "this service
 *   reports no issues", and the page says `Issues are not available` with the sentence `This service does not report issues.`
 *   It draws no list, no tabs, no New issue control and no error toast, and sends no other issues read.
 * - The flag is on and no tracker is connected (no `gh` installation and no token): the page draws `Connect a tracker`
 *   with the five trackers, each not connected with a Connect button that only goes to Settings > Source control.
 *
 * Not covered: a connected tracker whose list cannot be read (issues-states.spec.ts), and a tracker that needs a real account.
 */

test.setTimeout(90_000);

const WINDOW = { width: 1500, height: 1000 };

test("with the Issues flag off the trackers read answers 404 and the page says issues are not available", async ({ page }) => {
  const { service } = await startProject({ issues: false });
  try {
    await page.setViewportSize(WINDOW);
    const issuesCalls: string[] = [];
    page.on("response", (response) => {
      const url = new URL(response.url());
      if (url.pathname.startsWith("/api/issues")) issuesCalls.push(`${response.status()} ${url.pathname}`);
    });
    await page.goto(`${service.page}#/issues`);
    await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
    await expect(page.getByRole("heading", { name: "Issues are not available" })).toBeVisible();
    await expect(page.getByText("This service does not report issues.")).toBeVisible();

    // The service really answers 404 for the read, and the page asked for nothing else of the issues routes.
    expect(issuesCalls.length).toBeGreaterThan(0);
    expect(issuesCalls.every((call) => call === "404 /api/issues/trackers")).toBe(true);

    // Nothing of a list is drawn, and no error is shown for the 404.
    await expect(page.getByRole("group", { name: "State" })).toHaveCount(0);
    await expect(page.getByRole("search")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "New issue", exact: true })).toHaveCount(0);
    await expect(page.locator(".iss-rows")).toHaveCount(0);
    await expect(page.getByRole("heading", { name: "Connect a tracker" })).toHaveCount(0);
    await expect(page.getByRole("alert")).toHaveCount(0);
    await expect(page.getByText(/Couldn’t load|Can’t reach/)).toHaveCount(0);

    // A detail address says the same and stays quiet.
    await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
    await expect(page.getByRole("heading", { name: "Issues are not available" })).toBeVisible({ timeout: 30_000 });
    await expect(page.getByRole("alert")).toHaveCount(0);
  } finally {
    await service.stop();
  }
});

test("with the flag on and no tracker connected the page offers the five trackers and each Connect only goes to Settings", async ({ page }) => {
  const { service } = await startProject({ issues: true });
  try {
    await page.setViewportSize(WINDOW);
    // The service treats a gh executable on PATH as connected, even without credentials.
    // Preserve the real service's response on machines without gh and every token-backed tracker.
    await page.route("**/api/issues/trackers", async (route) => {
      const response = await route.fetch();
      const rows = await response.json() as TrackerRow[];
      const github = rows.find((row) => row.tracker === "github");
      if (github?.connected) {
        github.connected = false;
        github.detail = "gh is not installed";
        await route.fulfill({ response, json: rows });
      } else {
        await route.fulfill({ response });
      }
    });
    const READ_ONLY_POSTS = new Set(["/api/settings/preferences/query", "/api/settings/project-scopes"]);
    const writes: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      // Event-stream subscribes and scoped settings queries use POST without writing.
      if (
        url.pathname.startsWith("/api/") &&
        !url.pathname.startsWith("/api/stream/") &&
        !READ_ONLY_POSTS.has(url.pathname) &&
        request.method() !== "GET"
      ) writes.push(`${request.method()} ${url.pathname}`);
    });
    await page.goto(`${service.page}#/issues`);
    await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
    await expect(page.getByRole("heading", { name: "Connect a tracker" })).toBeVisible();
    await expect(page.getByText("Orbyn needs one tracker to list issues.")).toBeVisible();
    await expect(page.getByRole("heading", { name: "Issues are not available" })).toHaveCount(0);

    const items = page.locator(".iss-connect li");
    await expect(items).toHaveCount(5);
    await expect(items.locator("b")).toHaveText(["GitHub", "GitLab", "Azure DevOps", "Forgejo", "Linear"]);
    await expect(items.getByRole("button", { name: /^Connect / })).toHaveCount(5);
    await expect(items.filter({ hasText: "Connected" })).toHaveCount(0);
    await expect(page.getByRole("group", { name: "State" })).toHaveCount(0);

    await items.filter({ hasText: "Linear" }).getByRole("button", { name: "Connect Linear", exact: true }).click();
    await expect(page).toHaveURL(/#\/settings\/source-control\?tab=forges$/);
    await expect(page.getByRole("tab", { name: "Forges & Accounts" })).toHaveAttribute("aria-selected", "true", { timeout: 30_000 });
    // Going there changed nothing: no write was sent, and no token field was opened on the way.
    await expect(page.locator('input[type="password"]')).toHaveCount(0);
    expect(writes).toEqual([]);
  } finally {
    // Settings can still be fetching trackers when its tab becomes active.
    try { await page.unrouteAll({ behavior: "wait" }); }
    finally { await service.stop(); }
  }
});
