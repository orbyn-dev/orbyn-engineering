import { expect, test, type Page } from "@playwright/test";

/** Crew Preview against the mock: `crew`, `crew-<state>` turn the flag on; the default scenario leaves it off. */
async function open(page: Page, scenario: string, hash: string) {
  await page.goto(`/__mock/scenario/${scenario}`);
  await page.goto(`/${hash}`);
}

test("with Crew Preview off nothing of Crew is drawn", async ({ page }) => {
  await open(page, "default", "#/crew/approvals");
  await expect(page.getByRole("tablist", { name: "Crew" })).toHaveCount(0);
  await page.goto("/#/settings/crew");
  await expect(page.getByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("link", { name: "Crew", exact: true })).toHaveCount(0);
});

test("legacy #/crew/approvals redirects to the 3-tab Crew Home Inbox with no legacy Approval log table", async ({ page }) => {
  await open(page, "crew", "#/crew/approvals");
  await expect(page).toHaveURL(/#\/crew\/inbox$/);
  const tabs = page.getByRole("tablist", { name: "Crew" });
  await expect(tabs.getByRole("tab")).toHaveText([/^Team/, /^Activity/, /^Inbox/]);
  await expect(tabs.getByRole("tab", { name: /^Inbox/ })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("table", { name: "Approval log" })).toHaveCount(0);
  await expect(page.getByRole("link", { name: "Crew home" })).toHaveCount(0);
  await expect(page.getByRole("list", { name: "Needs you" })).toBeVisible();
});

test("moves between the 3 Crew tabs with the arrow keys", async ({ page }) => {
  await open(page, "crew", "#/crew/team");
  const tabs = page.getByRole("tablist", { name: "Crew" });
  await tabs.getByRole("tab", { name: "Team" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(page).toHaveURL(/#\/crew\/activity$/);
  await expect(page.getByRole("region", { name: "Reviewer ledger" })).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await expect(page).toHaveURL(/#\/crew\/inbox$/);
  await expect(page.getByRole("list", { name: "Needs you" })).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await expect(page).toHaveURL(/#\/crew\/team$/);
  await expect(page.getByRole("list", { name: "Crew team" })).toBeVisible();
});

test("a task stopped by a trip wire shows in Inbox and opens in Activity", async ({ page }) => {
  await open(page, "crew-tripwire", "#/crew/approvals");
  await expect(page).toHaveURL(/#\/crew\/inbox$/);
  await expect(page.getByRole("table", { name: "Approval log" })).toHaveCount(0);
  const stop = page.getByRole("list", { name: "Needs you" }).getByRole("listitem").filter({ hasText: "Stopped · too many denials" });
  await expect(stop).toBeVisible();
  await expect(stop).toContainText("Tighten the redirect allow-list");
  await expect(stop).toContainText("3 denials in a row stopped the task.");
  await stop.getByRole("button", { name: /^Open/ }).click();
  await expect(page).toHaveURL(/#\/crew\/activity\?task=task-client$/);
});

test("changes Settings -> Crew thread mode with the keyboard and the setting sticks", async ({ page }) => {
  await open(page, "crew", "#/settings/crew");
  await expect(page.getByRole("heading", { name: "Default team template" })).toBeVisible();
  const modeTabs = page.getByRole("tablist", { name: "Default mode for new threads" });
  const team = modeTabs.getByRole("tab", { name: "Chief of Staff (Team)" });
  const solo = modeTabs.getByRole("tab", { name: "Solo" });
  await expect(team).toHaveAttribute("aria-selected", "true");
  await team.focus();
  await page.keyboard.press("ArrowRight");
  await expect(solo).toHaveAttribute("aria-selected", "true");
  await page.reload();
  await expect(page.getByRole("tablist", { name: "Default mode for new threads" }).getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
});

test("legacy #/crew/background redirects to Crew Home Activity with no legacy 9-tab tables", async ({ page }) => {
  await open(page, "crew-background-empty", "#/crew/background");
  await expect(page).toHaveURL(/#\/crew\/activity$/);
  const tabs = page.getByRole("tablist", { name: "Crew" });
  await expect(tabs.getByRole("tab", { name: /^Activity/ })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("table", { name: "Approval log" })).toHaveCount(0);
  await expect(page.getByRole("table", { name: "Background crews" })).toHaveCount(0);
  await expect(page.getByRole("region", { name: "Reviewer ledger" })).toBeVisible();
});
