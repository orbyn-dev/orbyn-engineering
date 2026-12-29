import { expect, test } from "@playwright/test";
import { pullList } from "../../mock/fixtures/pulls";

for (const width of [320, 390, 1440]) {
  test(`report actions stay in view at 125% UI size on ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 880 });
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
      typography: { uiSize: 20 }, contrast: "more",
    })));
    // The Crew scenario has a finished run for #142. Supply the matching pull from the Reviews fixture.
    await page.route("**/api/projects/p-app/pulls/142", (route) => route.fulfill({ json: {
      pull: pullList().find((row) => row.pull.number === 142)!.pull, mergeable: "mergeable", reviewers: [],
      body: "", checks: [], comments: [], head_sha: "a41c9e2c0ffee0123456789abcdef0123456789a",
      base_sha: "def5678", additions: 4, deletions: 3, changed_files: 2, maintainer_can_modify: null, auto_merge: false,
    } }));
    await page.goto("/__mock/scenario/crew?to=/%23/pulls/p-app/142?run=1");
    await page.getByRole("button", { name: "Save as file", exact: true }).click();
    await expect(page.locator("html")).toHaveCSS("zoom", "1.25");
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeInViewport({ ratio: 1 });
    await dialog.getByRole("button", { name: "Preview what is saved or copied" }).click();
    await dialog.getByText("Technical details", { exact: true }).press("Enter");
    await expect(dialog.getByText("Current head", { exact: true })).toBeVisible();
    await expect(dialog).toBeInViewport({ ratio: 1 });
    const json = dialog.getByRole("button", { name: "Save JSON" });
    await expect(json).toBeInViewport({ ratio: 1 });
    const [download] = await Promise.all([page.waitForEvent("download"), json.click()]);
    expect(download.suggestedFilename()).toMatch(/\.json$/);
  });
}
