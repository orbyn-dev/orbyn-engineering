import { expect, test } from "@playwright/test";

/**
 * The reading layout once rendered a blank page with only the title bar: its main area was placed in a second grid
 * row that no longer exists, so it collapsed to its content. The sidebar is folded away there, the thread is one
 * column, and the page must fill the window. Runs in WebKit too when ORBYN_E2E_WEBKIT=1 (the app's web view).
 */
const THEMES = [
  ["light", { theme: "light" }],
  ["dark", { theme: "dark", darkPreset: null }],
  ["dim", { theme: "dark", darkPreset: "dim" }],
] as const;

for (const [name, theme] of THEMES) {
  test(`the reading layout fills the window and shows its thread, composer and no sidebar (${name})`, async ({ page }) => {
    await page.addInitScript(
      (prefs) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ workspaceLayout: "reading", sidebarCollapsed: true, ...prefs })),
      theme,
    );
    await page.setViewportSize({ width: 1280, height: 820 });
    await page.goto("/__mock/scenario/default");

    for (const hash of ["#/threads/t-done", "#/new"]) {
      await page.goto(`/${hash}`);
      const main = page.locator(".main");
      await expect(main).toBeVisible();
      // One row, from the window's top edge to its bottom edge, not a content-sized strip below a gap.
      await expect.poll(async () => (await main.boundingBox())?.y).toBe(0);
      await expect.poll(async () => Math.round((await main.boundingBox())?.height ?? 0)).toBe(820);
      await expect(page.getByRole("textbox", { name: /^Message|Ask anything/ }).first()).toBeVisible();
      await expect(page.getByRole("navigation", { name: "Workspace" })).toBeHidden();
      expect(await page.evaluate(() => document.body.innerText.length), hash).toBeGreaterThan(150);
    }
    await page.goto("/#/threads/t-done");
    await expect(page.getByRole("heading", { name: "Explain how the event log resumes" })).toBeVisible();
  });
}

for (const [width, route, reading] of [
  [641, "appearance", false],
  [768, "appearance", false],
  [900, "appearance", false],
  [1024, "general", true],
  [1440, "providers", false],
  [1440, "appearance/theme-editor", false],
] as const) {
  test(`settings title aligns with content when navigation is hidden at ${width}px (${route})`, async ({ page }) => {
    if (reading) {
      await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ workspaceLayout: "reading", sidebarCollapsed: true })));
    }
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/__mock/scenario/default");
    await page.goto(`/#/settings/${route}`);
    // Settings docks its sidebar from 768px. Reading mode and <= 767px start with it folded.
    if (!reading && width >= 768) await page.getByRole("button", { name: "Hide sidebar", exact: true }).click();
    await expect(page.locator('.shell[data-nav="hidden"] > .titlebar[data-bar="float"]')).toBeVisible();
    const title = page.locator(".settings-head .settings-title");
    const body = page.locator(".settings-body");
    await expect(title).toBeVisible();
    await expect(body).toBeVisible();
    if (route === "providers") await expect(body.locator(".provider-workspace")).toBeVisible();
    const bar = page.locator('.titlebar[data-bar="float"]');
    const controls = bar.getByRole("button");
    await expect(controls.first()).toBeVisible();
    // #4591 retired the editor. Its old address now shows General without a subpage breadcrumb.
    if (route === "appearance/theme-editor") {
      await expect(title).toHaveText("General");
      await expect(page.locator(".settings-crumbs a")).toHaveCount(0);
    }
    if (width === 1440) {
      // Settings stays flush-left with its body below the floating title bar.
      const titlebarH = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--titlebar-h").trim());
      await expect(page.locator(".settings-main")).toHaveCSS("padding-top", titlebarH);
    }
    await expect.poll(async () => {
      const rect = await title.boundingBox();
      if (!rect) return false;
      return controls.evaluateAll((buttons, title) => buttons.every(button => {
        const b = button.getBoundingClientRect();
        return b.right <= title.x || b.left >= title.x + title.width || b.bottom <= title.y || b.top >= title.y + title.height;
      }), rect);
    }).toBe(true);
    await expect.poll(async () => {
      const titleX = (await title.boundingBox())?.x ?? -1;
      const contentX = await body.evaluate((element) => element.getBoundingClientRect().left + parseFloat(getComputedStyle(element).paddingLeft));
      return Math.abs(titleX - contentX);
    }).toBeLessThanOrEqual(1);
  });
}

for (const workspaceLayout of ["console", "reading"]) {
  test(`zoomed ${workspaceLayout} keeps transcript links and the composer reachable`, async ({ page }) => {
    await page.addInitScript(layout => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ workspaceLayout: layout })), workspaceLayout);
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    const transcript = page.locator(".transcript");
    const spec = transcript.getByRole("link", { name: "the AG-UI event spec" });
    const file = transcript.getByRole("button", { name: /compare_and_set_previous_state_transition\.rs/ });
    const composer = page.getByRole("textbox", { name: /^Message/ });
    for (const [width, height] of [[213, 440], [195, 425], [160, 330], [320, 660], [390, 850]] as const) {
      await page.setViewportSize({ width, height });
      await expect(spec).toBeAttached();
      await expect.poll(() => transcript.evaluate(el => el.clientHeight)).toBeGreaterThan(0);
      for (const control of [spec, file, composer]) {
        await control.focus();
        await expect(control).toBeFocused();
        await control.click({ trial: true, timeout: 4000 });
      }
    }
  });
}
