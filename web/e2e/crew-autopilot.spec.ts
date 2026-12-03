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

test("reads the approval log, opens one request's chain and closes it with Escape", async ({ page }) => {
  await open(page, "crew", "#/crew/approvals");
  const table = page.getByRole("table", { name: "Approval log" });
  // Each request the ledger holds, drawn once in its own words and with the result it got. The two-key disagreement is
  // stored twice (its own row and the denial it caused) and the log lists it once, so the request that reads "Run node
  // db/gen-migration.js" names one row while the ledger holds two.
  const request = (name: string) => table.getByRole("row").filter({ hasText: name });
  const expected: [name: string, result: string][] = [
    ["Publish the package to the registry", "Denied · for your review"],
    ["Run node db/gen-migration.js", "Keys disagree · denied"],
    ["Run scripts/gen.sh", "Denied by lead"],
    ["Write ../shared/config.json", "Denied by rule"],
    ["Install zod@3.24.1", "Allowed"],
    ["Read auth/redirect.ts", "Allowed"],
  ];
  for (const [name, result] of expected) {
    await expect(request(name)).toHaveCount(1);
    await expect(request(name)).toContainText(result);
  }
  await table.getByRole("button", { name: /Install zod/ }).click();
  const drawer = page.getByRole("complementary", { name: "Install zod@3.24.1" });
  await expect(drawer).toBeFocused();
  await expect(drawer).toContainText("Second key: yes");
  await page.keyboard.press("Escape");
  await expect(drawer).toHaveCount(0);
  // Another request, by keyboard: Enter on the focused row button opens it.
  await table.getByRole("button", { name: /Publish the package/ }).focus();
  await page.keyboard.press("Enter");
  const person = page.getByRole("complementary", { name: "Publish the package to the registry" });
  await expect(person).toContainText("not blocking anything");
  // Answering is not connected yet: the control says so instead of doing nothing.
  await expect(person.getByRole("button", { name: "Dismiss" })).toBeDisabled();
});

test("moves between the Crew tabs with the arrow keys", async ({ page }) => {
  await open(page, "crew", "#/crew/approvals");
  await page.getByRole("tab", { name: "Approvals" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(page).toHaveURL(/#\/crew\/trust$/);
  await expect(page.getByRole("table", { name: "By engine" })).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await expect(page).toHaveURL(/#\/crew\/background$/);
  await expect(page.getByRole("table", { name: "Background crews" })).toBeVisible();
});

test("a long log filters the loaded requests and reads the next page on scroll", async ({ page }) => {
  await open(page, "crew-many", "#/crew/approvals");
  await expect(page.getByRole("status").filter({ hasText: "Showing" })).toContainText("of the 18 loaded requests");
  await page.getByRole("button", { name: /^Denied by rule/ }).click();
  await expect(page.getByRole("table", { name: "Approval log" }).getByRole("row").nth(1)).toContainText("Denied by rule");
  await page.getByRole("button", { name: /^All \d/ }).click();
  await page.getByRole("region", { name: "Requests" }).evaluate((el) => { el.scrollTop = el.scrollHeight; });
  await expect(page.getByRole("status").filter({ hasText: "Showing" })).toContainText("of the 36 loaded requests");
});

test("a task stopped by a trip wire is amber and says nothing was lost", async ({ page }) => {
  await open(page, "crew-tripwire", "#/crew/approvals");
  const stop = page.getByRole("region", { name: "Stopped: task-client" });
  await expect(stop).toContainText("Nothing was lost; its worktree is intact.");
  // The denials that stopped it, oldest first as they happened, each with the rule or the lead's reason it was
  // denied by and the result the row draws.
  const denied = stop.getByRole("table", { name: "Denied requests" });
  await expect(denied).toContainText(/Write \.\.\/client\/api\.ts[\s\S]*Run scripts\/gen\.sh[\s\S]*Fetch https:\/\/cdn\.example\/spec/);
  const denial = (name: string) => denied.getByRole("row").filter({ hasText: name });
  await expect(denial("Write ../client/api.ts")).toContainText("Writing or deleting outside the worktree");
  await expect(denial("Write ../client/api.ts")).toContainText("Denied by rule");
  await expect(denial("Run scripts/gen.sh")).toContainText("Not in the brief");
  await expect(denial("Run scripts/gen.sh")).toContainText("Denied by lead");
  await expect(denial("Fetch https://cdn.example/spec")).toContainText("Network to hosts the repo hasn’t allowed");
  await expect(denial("Fetch https://cdn.example/spec")).toContainText("Denied by rule");
  await stop.getByRole("button", { name: "Review the denials" }).click();
  await expect(stop.getByRole("table", { name: "Denied requests" })).toBeFocused();
});

test("changes Autopilot in Settings with the keyboard and the setting sticks", async ({ page }) => {
  await open(page, "crew", "#/settings/crew");
  const full = page.getByRole("radio", { name: /^Full\s*Default/ });
  await expect(full).toBeChecked();
  await full.focus();
  await page.keyboard.press("ArrowRight");
  await expect(full).toBeChecked();
  await page.keyboard.press("ArrowLeft");
  await expect(page.getByRole("radio", { name: /^On/ })).toBeChecked();
  await expect(page.getByRole("radio", { name: /^On/ })).not.toHaveAttribute("aria-disabled");
  await page.keyboard.press("ArrowLeft");
  await expect(page.getByRole("radio", { name: /^Off/ })).toBeChecked();
  await expect(page.getByText("Off: agents will ask you")).toBeVisible();
  await page.reload();
  await expect(page.getByRole("radio", { name: /^Off/ })).toBeChecked();
});

test("background crews with none yet offer the templates, and a template opens the create dialog", async ({ page }) => {
  await open(page, "crew-background-empty", "#/crew/background");
  await expect(page.getByText("No background crews yet")).toBeVisible();
  await expect(page.getByRole("button", { name: "New background crew" })).toHaveCount(0);
  await expect(page.getByRole("table", { name: "Triggers" })).toBeVisible();
  await page.getByRole("button", { name: "Use the Dependency bump template" }).click();
  const dialog = page.getByRole("dialog", { name: /New background crew/ });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText("It is created off. Turn it on when you want its trigger to start runs. It is kept on this device.")).toBeVisible();
  await expect(dialog.getByLabel("Turns", { exact: true })).toHaveValue("40");
  await expect(dialog.getByLabel("Minutes")).toHaveValue("60");
});
