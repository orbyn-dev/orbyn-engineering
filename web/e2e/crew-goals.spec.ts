import { expect, test } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
    welcomeDone: true, foldersNotice: false, projectFolders: true,
  })));
});

for (const width of [320, 1440]) {
  test("Crew goal, evidence and controls at " + width + " px", async ({ page }) => {
    await page.setViewportSize({ width, height: 850 });
    await page.goto("/__mock/scenario/crew-goals?to=/%23/threads/t-done");
    await page.getByRole("link", { name: /See parallel runs/ }).click();
    await expect(page).toHaveURL(/#\/crew\/activity\?project=p-app&goal=t-done$/);
    const panel = page.getByRole("region", { name: "Parallel runs" });
    await expect(panel.getByRole("heading", { name: "Improve invoice exports" })).toBeVisible();
    const details = panel.getByRole("region", { name: "Task evidence" });
    await expect(details).toContainText("Expected 12 rows, received 13");
    const review = panel.getByRole("button", { name: /^Review changes/ });
    await review.press("Enter");
    await expect(details).toBeFocused();
    await expect(details).toContainText("Waiting for Check CSV download");
    await details.press("Escape");
    await expect(review).toBeFocused();
    await panel.getByRole("radio", { name: "Timeline" }).click();
    await expect(panel.locator(".cg-track")).toHaveCount(4);
    await expect(review).toHaveAttribute("aria-pressed", "true");
    expect(await panel.evaluate((element) => Math.max(...[element, ...element.querySelectorAll(".cg-row, .cg-grid, .cg-detail")].map((row) => row.scrollWidth - row.clientWidth)))).toBeLessThanOrEqual(1);
    await panel.getByRole("button", { name: "Pause", exact: true }).click();
    await expect(panel).toContainText("New assignments are paused");
    await panel.getByRole("button", { name: "Resume" }).click();
    await expect(panel.getByRole("button", { name: "Pause", exact: true })).toBeVisible();
    await panel.getByRole("button", { name: "Stop", exact: true }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Stop goal" }).click();
    await expect(panel).toContainText("Parallel runs · Stopped");
  });
}

test("Team slash picker starts a goal only through the person route", async ({ page }) => {
  await page.goto("/__mock/scenario/crew-goals?to=/%23/threads/t-tools");
  const field = page.locator(".composer textarea").first();
  await field.fill("/");
  await page.getByRole("option", { name: /crew-goal/ }).click();
  const dialog = page.getByRole("dialog", { name: "Run a Crew goal" });
  await dialog.getByLabel("Objective").fill("Fix midnight exports");
  await dialog.getByLabel("Acceptance checks").fill("Pass CSV and date tests");
  const started = page.waitForRequest((req) => req.method() === "POST" && req.url().endsWith("/api/crew/threads/t-tools/goal/start"));
  await dialog.getByRole("button", { name: "Start goal" }).click();
  expect((await started).postDataJSON()).toEqual({
    prompt: "Run as a Crew goal\nObjective: Fix midnight exports\nAcceptance: Pass CSV and date tests\nDelivery: patch",
  });
  await expect(dialog).not.toBeVisible();
  await page.getByRole("link", { name: /See parallel runs/ }).click();
  await expect(page.getByRole("region", { name: "Parallel runs" }).getByRole("heading", { name: "Fix midnight exports" })).toBeVisible();
});
