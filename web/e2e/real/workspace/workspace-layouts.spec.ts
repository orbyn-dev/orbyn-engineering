import { expect, test } from "@playwright/test";
import { startProject } from "../service";

test("Chat, Work, Inbox and preferences fit the active desktop and phone theme", async ({ page }, info) => {
  test.setTimeout(150_000);
  const { service, projectId } = await startProject({ fakeEngines: true, builtUi: true, issues: true });
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  try {
    await page.goto(`${service.page}#/new/${projectId}`);
    await expect(page.getByRole("textbox", { name: "Message" })).toBeVisible();
    const screens = [
      ["preferences", "settings/appearance"], ["chat", "new/" + projectId],
      ["crew", "crew/team"], ["inbox", "crew/inbox?project=" + projectId],
      ["scheduled", "tasks"], ["reviews", "pulls"], ["issues", "issues"],
    ] as const;
    for (const theme of ["Light", "Dark", "Dim"]) {
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto(`${service.page}#/settings/appearance`);
      const themes = page.getByRole("radiogroup", { name: "Theme", exact: true });
      await themes.getByRole("radio", { name: theme, exact: true }).click();
      await expect(page.locator("html")).toHaveAttribute("data-theme", theme === "Light" ? "light" : "dark");
      if (theme === "Dim") await expect(page.locator("html")).toHaveAttribute("data-preset", "dim");
      for (const width of [1440, 390]) {
        await page.setViewportSize({ width, height: width === 390 ? 800 : 900 });
        for (const [label, route] of screens) {
          await page.goto(`${service.page}#/${route}`);
          await expect(page.locator("main#main")).toBeVisible();
          await expect(page.locator("main#main")).not.toBeEmpty();
          await expect(page.locator("main#main")).toContainText(/\w/);
          await page.evaluate(async () => {
            await document.fonts.ready;
            await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
          });
          await expect.soft(page.getByText("Something went wrong", { exact: true }), label).toHaveCount(0);
          expect.soft(await page.evaluate(() => document.documentElement.scrollWidth), label).toBeLessThanOrEqual(width);
          if (label !== "preferences" && label !== "chat") {
            await expect.soft(page.locator(".sidebar .thread-row, .sidebar .nested-bots"), label).toHaveCount(0);
          }
          await page.screenshot({ path: info.outputPath(`${theme}-${width}-${label}.png`), animations: "disabled" });
        }
      }
    }
    expect(errors).toEqual([]);
  } finally {
    await service.stop();
  }
});
