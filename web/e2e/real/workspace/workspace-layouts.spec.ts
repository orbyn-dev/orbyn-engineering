import { expect, test, type Page } from "@playwright/test";
import type { ForgeStatus } from "../../../src/generated/ForgeStatus";
import type { TrackerRow } from "../../../src/generated/TrackerRow";
import { startProject } from "../service";

// Forge and tracker discovery independently probe the host CLI. Keep the real
// repository and lists, fixing only the account states used by these layouts.
async function githubAccount(page: Page, signedIn: boolean) {
  const forge: ForgeStatus = {
    id: "github", name: "GitHub", program: "gh", installed: true, version: null,
    enabled: true, signed_in: signedIn, problem: null, accounts: signedIn ? ["fixture"] : [],
    ...(signedIn ? { viewer: "fixture" } : {}),
  };
  await page.route("**/api/forges", (route) => route.fulfill({ json: [forge] }));
}

async function expectReviewInset(page: Page, heading: string) {
  const state = page.getByRole("heading", { name: heading, exact: true });
  await expect(state).toBeInViewport({ ratio: 1 });
  const title = await page.getByRole("heading", { name: "Reviews", exact: true }).boundingBox();
  const rail = await page.getByRole("region", { name: "Pull requests list" }).boundingBox();
  const notice = await state.boundingBox();
  expect(Math.abs(title!.x - notice!.x)).toBeLessThanOrEqual(1);
  expect(notice!.x - rail!.x - rail!.width).toBeGreaterThanOrEqual(16);
}

for (const theme of ["Light", "Dark", "Dim"]) {
  test(`Chat, Work, Inbox and preferences fit the ${theme} theme on desktop and phone`, async ({ page }, info) => {
    test.setTimeout(150_000);
    const { service, projectId } = await startProject({ fakeEngines: true, builtUi: true, issues: true });
    const errors: string[] = [];
    page.on("pageerror", error => errors.push(error.message));
    try {
      await githubAccount(page, true);
      const trackers: TrackerRow[] = [
        { tracker: "github", connected: false }, { tracker: "gitlab", connected: false },
        { tracker: "azure_devops", connected: false }, { tracker: "forgejo", connected: false },
        { tracker: "linear", connected: false },
      ];
      await page.route("**/api/issues/trackers", (route) => route.fulfill({ json: trackers }));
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
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto(`${service.page}#/settings/appearance`);
      const mode = themes.getByRole("radio", { name: theme === "Dim" ? "Dark" : theme, exact: true });
      const dim = page.getByRole("radiogroup", { name: "Dark theme", exact: true }).getByRole("radio", { name: "Dim", exact: true });
      await mode.click();
      if (theme === "Dim") await dim.click();
      await expect(page.locator("html")).toHaveAttribute("data-theme", theme === "Light" ? "light" : "dark");
      if (theme === "Dim") await expect(page.locator("html")).toHaveAttribute("data-preset", "dim");
      for (const width of [1440, 390]) {
        await page.setViewportSize({ width, height: width === 390 ? 800 : 900 });
        for (const [label, route, content] of screens) {
          await page.goto(`${service.page}#/${route}`);
          await expect(content, label).toBeVisible();
          await expect(content, label).toBeInViewport();
          if (label === "preferences") {
            await expect(mode).toBeChecked();
            if (theme === "Dim") await expect(dim).toBeChecked();
          }
          if (label === "issues") await expect(page.getByRole("button", { name: "Connect", exact: true })).toHaveCount(trackers.length);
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
            if (width === 1440) await expectReviewInset(page, "No pull requests yet.");
          }
          await page.screenshot({ path: info.outputPath(`${theme}-${width}-${label}.png`), animations: "disabled" });
        }
      }
      expect(errors).toEqual([]);
    } finally {
      await service.stop();
    }
  });
}

test("Reviews offers GitHub sign-in in the desktop detail and on the phone", async ({ page }) => {
  const { service } = await startProject({ fakeEngines: true, builtUi: true });
  try {
    await githubAccount(page, false);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${service.page}#/pulls`);
    const list = page.getByRole("region", { name: "Pull requests list" });
    await expect(list.getByText("Sign in to see pull requests", { exact: true })).toBeInViewport({ ratio: 1 });
    const signIn = "Sign in to GitHub";
    await expectReviewInset(page, signIn);
    const action = page.getByRole("button", { name: signIn, exact: true });
    await expect(action).toBeInViewport({ ratio: 1 });
    await page.setViewportSize({ width: 390, height: 800 });
    await expect(list).toHaveCount(0);
    await expect(page.getByRole("heading", { name: signIn, exact: true })).toBeInViewport({ ratio: 1 });
    await expect(action).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("button", { name: "Not now" })).toBeInViewport({ ratio: 1 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
    await action.click();
    await expect(page).toHaveURL(/#\/settings\/source-control\?tab=forges$/);
    await expect(page.getByRole("tab", { name: "Forges & Accounts" })).toHaveAttribute("aria-selected", "true", { timeout: 30_000 });
  } finally {
    await service.stop();
  }
});
