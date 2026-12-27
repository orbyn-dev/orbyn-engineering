import { expect, test, type Page } from "@playwright/test";

async function mockSkillsCatalog(page: Page, delayMs = 0) {
  await page.route("**/api/skills", async (route) => {
    const response = await route.fetch();
    const catalog = await response.json();
    const examples = catalog.skills;
    catalog.skills = Array.from({ length: 45 }, (_, index) => ({
      ...examples[index % examples.length],
      name: `skill-${String(index).padStart(2, "0")}`,
    }));
    if (delayMs > 0) await new Promise((resolve) => setTimeout(resolve, delayMs));
    await route.fulfill({ response, json: catalog });
  });
}

test("Back restores the skills list position and focus after opening a card", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  // The list can arrive after the route has already been displayed.
  await mockSkillsCatalog(page, 300);
  await page.goto("/__mock/scenario/default?to=/%23/skills");
  const content = page.locator(".skills-content");
  const card = page.locator('[data-skill="skill-21"]');
  await expect(card).toBeAttached();
  // Row heights depend on wrapping. Leave the whole card visible at a non-default
  // offset so neither the click nor focus restoration has to reveal a clipped row.
  await card.evaluate((element) => element.scrollIntoView({ block: "start" }));
  const position = await content.evaluate((element) => {
    element.scrollTop -= 80;
    return element.scrollTop;
  });
  expect(position).toBeGreaterThan(0);
  await expect(card).toBeInViewport({ ratio: 1 });
  await card.click();
  await expect(page.getByRole("heading", { name: "skill-21" })).toBeFocused();
  await page.goBack();
  await expect(card).toBeFocused();
  await expect.poll(() => content.evaluate((element) => element.scrollTop)).toBe(position);
  await page.goForward();
  await expect(page.getByRole("heading", { name: "skill-21" })).toBeFocused();
  await page.goBack();
  await expect(card).toBeFocused();
  await expect.poll(() => content.evaluate((element) => element.scrollTop)).toBe(position);
});

test("Back keeps the focused skill visible after the layout changes", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await mockSkillsCatalog(page);
  await page.goto("/__mock/scenario/default?to=/%23/skills");
  const content = page.locator(".skills-content");
  const card = page.locator('[data-skill="skill-21"]');
  await expect(card).toBeAttached();
  await content.evaluate((element) => { element.scrollTop = 700; });
  await card.click();
  await page.setViewportSize({ width: 375, height: 768 });
  await page.goBack();
  await expect(card).toBeFocused();
  await expect.poll(async () => {
    const container = await content.boundingBox();
    const target = await card.boundingBox();
    return !!container && !!target && target.y >= container.y && target.y + target.height <= container.y + container.height;
  }).toBe(true);
});
