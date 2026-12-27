import { expect, test } from "@playwright/test";

/**
 * The model picker's width at a phone-width window, measured as the browser computes it. The stylesheet has a 640 px rule for
 * the picker (300 px), and a base rule sets the 380 px wide width; only the computed width says which one wins.
 */
test("the model picker is at most 300 px wide in a 600 px window and 380 px in a 1200 px one", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 800 });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const open = async () => {
    await page.getByRole("button", { name: "Composer actions" }).click();
    await page.getByRole("menuitem", { name: /^Model/ }).click();
    const picker = page.getByRole("dialog", { name: "Choose a model" });
    await expect(picker).toBeVisible();
    return picker;
  };
  const picker = await open();
  await expect(picker).not.toHaveClass(/has-claude-paths/);
  const narrow = await picker.evaluate((element) => element.getBoundingClientRect().width);
  expect(narrow).toBeLessThanOrEqual(300);
  await page.keyboard.press("Escape");
  await expect(picker).toBeHidden();
  await expect(page.getByRole("menu", { name: "Composer actions" })).toBeHidden();
  await page.setViewportSize({ width: 1200, height: 800 });
  const wide = await (await open()).evaluate((element) => element.getBoundingClientRect().width);
  expect(wide).toBeGreaterThan(370);
  expect(wide).toBeLessThanOrEqual(380);
});

for (const width of [320, 1440]) {
  test(`long model names keep the action and selected option readable at ${width}px`, async ({ page }) => {
    const modelName = "LongUnbrokenModelName".repeat(5);
    const label = width === 320 ? `Claude ${modelName}` : `long-provider/${modelName}`;
    await page.route(/\/api\/engines\/claude\/models(?:\?|$)/, async (route) => {
      const response = await route.fetch();
      const catalog = await response.json();
      const model = catalog.models.find((row: { id: string }) => row.id === "sonnet");
      Object.assign(model, { id: "claude-opus-5-5", label });
      await route.fulfill({ response, json: catalog });
    });
    await page.setViewportSize({ width, height: 800 });
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    await page.getByRole("button", { name: "Composer actions" }).click();
    const menu = page.getByRole("menu", { name: "Composer actions" });
    const action = menu.getByRole("menuitem", { name: /^Model/ });
    await expect(action.locator(".composer-plus-val")).toContainText(modelName);
    await expect(action).toHaveAttribute("title", label);
    await expect(action).toHaveAccessibleName(`Model ${label}`);
    const geometry = await action.evaluate((row) => {
      const label = row.querySelector<HTMLElement>(".composer-plus-label")!;
      const value = row.querySelector<HTMLElement>(".composer-plus-val")!;
      const chevron = row.querySelector<HTMLElement>(".composer-plus-chev")!;
      return {
        readable: label.clientWidth >= label.scrollWidth,
        valueWidth: value.clientWidth,
        chevronFits: chevron.getBoundingClientRect().right <= row.getBoundingClientRect().right,
      };
    });
    expect(geometry.readable).toBe(true);
    expect(geometry.valueWidth).toBeGreaterThan(20);
    expect(geometry.chevronFits).toBe(true);
    expect(await menu.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
    await action.press("Enter");
    const option = page.getByRole("option", { selected: true, name: label });
    await expect(option).toBeVisible();
    expect(await option.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
    await page.keyboard.press("Escape");
    await expect(page.getByRole("button", { name: "Composer actions" })).toBeFocused();
  });
}

test("a long Harness profile wraps without squeezing the model name at phone width", async ({ page }) => {
  const profile = "ResearchAndDevelopment".repeat(3);
  const model = "gpt-5.4-mini";
  await page.setViewportSize({ width: 320, height: 800 });
  await page.addInitScript(({ profile, model }) => {
    const original = window.fetch;
    window.fetch = async (input, init) => {
      const response = await original(input, init);
      const path = new URL(response.url, location.href).pathname;
      if (path === "/api/engines") {
        const engines = await response.json();
        for (const engine of engines) {
          if (engine.id === "orbyn-harness") Object.assign(engine, { auth: "logged_in", problem: null });
        }
        return Response.json(engines);
      }
      if (path === "/api/engines/orbyn-harness/models") {
        const catalog = await response.json();
        catalog.models = [{ id: "research:" + model, label: profile + " · " + model, is_default: true, options: [] }];
        return Response.json(catalog);
      }
      return response;
    };
  }, { profile, model });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  await page.getByRole("button", { name: "Composer actions" }).click();
  await page.getByRole("menuitem", { name: /^Model/ }).click();
  const picker = page.getByRole("dialog", { name: "Choose a model" });
  await picker.getByRole("combobox", { name: "Search models" }).fill(model);
  const option = picker.getByRole("option", { name: model + " " + profile, exact: true });
  await expect(option).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  const size = await option.evaluate((row) => {
    const name = row.querySelector("b")!;
    const range = document.createRange();
    range.selectNodeContents(name);
    const pill = row.querySelector<HTMLElement>(".model-via-pill")!;
    return {
      lines: range.getClientRects().length,
      nextLine: pill.getBoundingClientRect().top >= name.getBoundingClientRect().bottom,
      overflow: row.scrollWidth - row.clientWidth,
    };
  });
  expect(size.lines).toBe(1);
  expect(size.nextLine).toBe(true);
  expect(size.overflow).toBeLessThanOrEqual(1);
});
