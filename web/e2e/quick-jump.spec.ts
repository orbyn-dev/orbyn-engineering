import { expect, test } from "@playwright/test";

test("eng2-quick-jump: narrow keyboard search distinguishes threads and opens the plan owner", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 780 });
  await page.goto("/__mock/scenario/invoice-jump?to=/%23/threads/t-tools");
  await expect(page.getByRole("button", { name: "Thread menu", exact: true })).toBeVisible();
  const reads: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (path.includes("session-plan")) reads.push(path);
  });
  await page.keyboard.press("ControlOrMeta+k");
  const palette = page.getByRole("dialog", { name: "Search chats" });
  const field = palette.getByRole("combobox", { name: "Search" });
  await field.fill("invoice");
  const dates = palette.getByRole("option", { name: /Check invoice dates orbyn-engineering-app · fix\/dates/ });
  const receipts = palette.getByRole("option", { name: /Check invoice dates marketing-site · fix\/receipts/ });
  const plan = palette.getByRole("option", { name: /Improve invoice exports Open session · orbyn-engineering-app · Check invoice dates 1\/3/ });
  await expect(plan).toBeVisible();
  await expect(dates).toHaveAttribute("data-active", "true");
  await expect(receipts).toBeVisible();
  expect(reads.filter((url) => url.endsWith("/session-plans"))).toEqual(["/api/projects/p-app/session-plans"]);
  expect(reads.some((url) => url.startsWith("/api/threads/t-done/"))).toBe(false);
  for (const element of [palette, palette.locator("#palette-list"), dates, receipts, plan]) {
    expect(await element.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
  }
  await field.press("ArrowDown");
  await expect(receipts).toHaveAttribute("data-active", "true");
  await field.press("ArrowDown");
  await expect(plan).toHaveAttribute("data-active", "true");
  await expect(plan).toBeInViewport();
  await expect(field).toBeFocused();
  await field.press("Enter");
  await expect(palette).toBeHidden();
  await expect(page).toHaveURL(/#\/threads\/t-done$/);
  await expect(page.getByRole("button", { name: "Thread menu", exact: true })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+k");
  await field.fill("invoice dates");
  await expect(dates).toHaveAttribute("data-active", "true");
  await field.press("ArrowDown");
  await expect(receipts).toHaveAttribute("data-active", "true");
  const duplicateKeys: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error" && message.text().includes("Encountered two children with the same key")) {
      duplicateKeys.push(message.text());
    }
  });
  await field.press("Enter");
  await expect(page).toHaveURL(/#\/threads\/t-empty$/);
  await expect(page.locator(".thread-stage[data-hero] .composer textarea")).toBeVisible();
  expect(duplicateKeys).toEqual([]);
});

test("project names and paths align with chat titles beside their icons", async ({ page }) => {
  await page.goto("/__mock/scenario/invoice-jump?to=/%23/threads/t-tools");
  await expect(page.locator(".transcript")).toBeVisible();
  await page.keyboard.press("ControlOrMeta+k");
  const palette = page.getByRole("dialog", { name: "Search chats" });
  const project = palette.locator(".palette-context").filter({ has: page.locator(".palette-title", { hasText: /^marketing-site$/ }) });
  const chat = palette.locator(".palette-context").filter({ has: page.getByText("Check invoice dates", { exact: true }) }).first();
  await expect(project).toBeVisible();
  for (const width of [1280, 375]) {
    await page.setViewportSize({ width, height: 800 });
    const left = await chat.locator(".palette-title").evaluate((el) => el.getBoundingClientRect().left);
    for (const selector of [".palette-title", "small"]) {
      const x = await project.locator(selector).evaluate((el) => el.getBoundingClientRect().left);
      expect(Math.abs(x - left)).toBeLessThanOrEqual(1);
    }
  }
});

for (const theme of ["light", "dark"] as const) {
  test(`Quick jump opens with complete rows and visible commands in ${theme}`, async ({ page, browserName }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.addInitScript((theme) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ theme })), theme);
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    await expect(page.locator(".transcript")).toBeVisible();
    await page.keyboard.press("ControlOrMeta+k");
    const palette = page.getByRole("dialog", { name: "Search chats" });
    await expect(palette).toHaveCSS("width", "560px");
    await expect(palette).toHaveCSS("border-radius", "14px");
    for (const label of ["Recent chats", "Commands", "New chat", "Add project", "Navigate", "Project launcher"]) {
      await expect(palette.getByText(label, { exact: true })).toBeInViewport({ ratio: 1 });
    }
    expect(await palette.evaluate((dialog) => {
      const edge = dialog.querySelector(".palette-foot")!.getBoundingClientRect().top;
      return Array.from(dialog.querySelectorAll('[role="option"]'), (entry) => entry.getBoundingClientRect())
        .some(({ top, bottom }) => top < edge - 0.5 && bottom > edge + 0.5);
    })).toBe(false);
    if (browserName === "chromium") {
      await page.emulateMedia({ forcedColors: "active" });
      await expect(palette).toHaveCSS("border-top-style", "solid");
      await expect(palette).toHaveCSS("border-top-width", "1px");
      await expect(palette.locator("[role=option][data-active]")).toHaveCSS("outline-style", "solid");
    }
  });
}
