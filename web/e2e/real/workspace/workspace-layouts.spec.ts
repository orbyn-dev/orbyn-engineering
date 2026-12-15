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
    // The shell and the loading announcement can be present before the
    // route chunk or its fixture data. Wait for each screen's own content.
    const themes = page.getByRole("radiogroup", { name: "Theme", exact: true });
    const screens = [
      ["preferences", "settings/appearance", themes],
      ["chat", "new/" + projectId, page.getByRole("textbox", { name: "Message", exact: true })],
      ["crew", "crew/team", page.getByRole("heading", { name: "Project Crew", exact: true })],
      ["inbox", "crew/inbox?project=" + projectId, page.getByRole("button", { name: "View activity", exact: true })],
      ["scheduled", "tasks", page.getByRole("button", { name: "New task", exact: true })],
      ["reviews", "pulls", page.getByRole("region", { name: "Pull requests list" }).getByText("No open pull requests", { exact: true })],
      ["issues", "issues", page.getByRole("heading", { name: "Connect a tracker", exact: true })],
    ] as const;
    for (const theme of ["Light", "Dark", "Dim"]) {
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto(`${service.page}#/settings/appearance`);
      await themes.getByRole("radio", { name: theme, exact: true }).click();
      await expect(page.locator("html")).toHaveAttribute("data-theme", theme === "Light" ? "light" : "dark");
      if (theme === "Dim") await expect(page.locator("html")).toHaveAttribute("data-preset", "dim");
      for (const width of [1440, 390]) {
        await page.setViewportSize({ width, height: width === 390 ? 800 : 900 });
        for (const [label, route, content] of screens) {
          await page.goto(`${service.page}#/${route}`);
          await expect(content, label).toBeVisible();
          await expect(content, label).toBeInViewport();
          if (label === "preferences") await expect(themes.getByRole("radio", { name: theme, exact: true })).toBeChecked();
          if (label === "chat") await expect(content).toBeEnabled();
          if (label === "crew") await expect(page.getByRole("button", { name: "Set up with Chief of Staff" })).toBeVisible();
          await expect(page.locator("html")).toHaveAttribute("data-theme", theme === "Light" ? "light" : "dark");
          if (theme === "Dim") await expect(page.locator("html")).toHaveAttribute("data-preset", "dim");
          await page.evaluate(async () => {
            await document.fonts.ready;
            await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
          });
          await expect.soft(page.getByText("Something went wrong", { exact: true }), label).toHaveCount(0);
          expect.soft(await page.evaluate(() => document.documentElement.scrollWidth), label).toBeLessThanOrEqual(width);
          if (label !== "preferences" && label !== "chat") {
            await expect.soft(page.locator(".sidebar .thread-row, .sidebar .nested-bots"), label).toHaveCount(0);
          }
          if (label === "reviews") {
            await expect(content).toBeInViewport({ ratio: 1 });
            if (width === 1440) {
              const empty = page.getByRole("heading", { name: "No pull requests yet.", exact: true });
              await expect(empty).toBeInViewport();
              const title = await page.getByRole("heading", { name: "Reviews", exact: true }).boundingBox();
              const rail = await page.getByRole("region", { name: "Pull requests list" }).boundingBox();
              const notice = await empty.boundingBox();
              expect(Math.abs(title!.x - notice!.x)).toBeLessThanOrEqual(1);
              expect(notice!.x - rail!.x - rail!.width).toBeGreaterThanOrEqual(16);
            }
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
