import { expect, test } from "@playwright/test";
import type { SessionPlanState } from "../../src/generated/SessionPlanState";

async function openMissionDetails(page: import("@playwright/test").Page) {
  const show = page.getByRole("button", { name: "Show mission details" });
  if (await show.isVisible().catch(() => false)) {
    await show.click();
  }
}

async function expectCleanPill(page: import("@playwright/test").Page, summary: string) {
  const dock = page.getByRole("region", { name: "Mission dock" });
  await expect(dock).toBeVisible();
  await openMissionDetails(page);
  const pill = page.getByRole("region", { name: "To-dos" });
  await expect(pill).toBeVisible();
  const head = pill.getByRole("button", { name: "To-dos · " + summary });
  await expect(head).toHaveAttribute("aria-expanded", "true");
  await expect(pill).not.toContainText(/Policy|Projection|Save as workflow|Workflows/);
  return { pill, head };
}

async function expectSymmetricAboveComposer(page: import("@playwright/test").Page) {
  const pillBox = await page.getByRole("region", { name: "To-dos" }).boundingBox();
  const composerBox = await page.locator(".composer-box, .crew-direct-composer").first().boundingBox();
  expect(pillBox).not.toBeNull();
  expect(composerBox).not.toBeNull();
  expect(pillBox!.y + pillBox!.height).toBeLessThanOrEqual(composerBox!.y + 2);
  expect(Math.abs((pillBox!.x + pillBox!.width / 2) - (composerBox!.x + composerBox!.width / 2))).toBeLessThanOrEqual(4);
  expect(pillBox!.x).toBeGreaterThanOrEqual(0);
  expect(pillBox!.x + pillBox!.width).toBeLessThanOrEqual(page.viewportSize()!.width);
}

test("Solo live provider plan renders as one clean To-do pill above the composer", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-approval");
  const { pill, head } = await expectCleanPill(page, "1 done · 1 active · 2 pending");
  await expectSymmetricAboveComposer(page);

  await expect(head).toHaveAttribute("aria-expanded", "true");
  const list = pill.getByRole("list", { name: "To-dos in source order" });
  await expect(list.getByRole("listitem")).toHaveCount(4);
  await expect(list.getByRole("listitem").nth(0)).toContainText("Find where driver exit is observed");
  await expect(list.locator(".crew-todo-dot.done")).toHaveCount(1);
  await expect(list.locator(".crew-todo-dot.ongoing")).toHaveCount(1);
  await expect(list.locator(".crew-todo-dot.idle")).toHaveCount(2);
  await expect(list.getByRole("listitem").nth(0)).toHaveAttribute("data-status", "done");
  await expect(list.getByRole("listitem").nth(1)).toHaveAttribute("data-status", "ongoing");
  await expect(list.getByRole("listitem").nth(2)).toHaveAttribute("data-status", "idle");
});

test("Chief attached SessionPlan uses the same pill with workflow actions outside it", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
  const { pill } = await expectCleanPill(page, "3 done · 1 active · 6 pending");
  const actions = page.locator(".crew-chief-plan-actions");
  await expect(actions.getByRole("button", { name: "Workflows" })).toBeVisible();
  await expect(actions.getByRole("button", { name: "Save as workflow" })).toBeVisible();
  await expect(pill.getByRole("button", { name: "Workflows" })).toHaveCount(0);
  await expectSymmetricAboveComposer(page);

  const list = pill.getByRole("list", { name: "To-dos in source order" });
  await expect(list.getByRole("listitem")).toHaveCount(10);
  await expect(list.locator(".crew-todo-dot.done")).toHaveCount(3);
  await expect(list.locator(".crew-todo-dot.ongoing")).toHaveCount(1);
  await expect(list.locator(".crew-todo-dot.idle")).toHaveCount(6);
});

test("Narrow 390px To-do pill truncates single-line items without horizontal overflow", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 900 });
  await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
  const { pill } = await expectCleanPill(page, "3 done · 1 active · 6 pending");
  await expectSymmetricAboveComposer(page);
  const list = pill.getByRole("list", { name: "To-dos in source order" });
  const layout = await list.evaluate((element) => {
    const first = element.querySelector(".crew-todo-content") as HTMLElement;
    const style = getComputedStyle(element);
    const item = getComputedStyle(first);
    return {
      maxHeight: style.maxHeight,
      overflowY: style.overflowY,
      textOverflow: item.textOverflow,
      whiteSpace: item.whiteSpace,
      sideways: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    };
  });
  expect(layout).toEqual({ maxHeight: "180px", overflowY: "auto", textOverflow: "ellipsis", whiteSpace: "nowrap", sideways: 0 });
  await expectSymmetricAboveComposer(page);
});

test.describe("To-do disclosure", () => {
  test.use({ hasTouch: true });

  test("only clipped titles disclose their full text and stay within the list", async ({ page }) => {
    const title = "W".repeat(48);
    await page.setViewportSize({ width: 390, height: 900 });
    await page.route("**/api/threads/t-done/session-plan", async (route) => {
      const response = await route.fetch();
      const state: SessionPlanState = await response.json();
      const [done, active] = state.plan?.steps ?? [];
      if (!done || !active) throw new Error("Expected two seeded plan steps");
      done.title = title;
      active.title = "Verify";
      await route.fulfill({ response, json: state });
    });
    await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
    const { pill, head } = await expectCleanPill(page, "3 done · 1 active · 6 pending");
    const list = pill.getByRole("list");
    const toggle = list.getByRole("button", { name: title, exact: true });
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await expect(list.getByText("Verify", { exact: true })).toBeVisible();
    await expect(list.getByRole("button", { name: "Verify" })).toHaveCount(0);
    const content = toggle.locator(".crew-todo-content");
    expect(await content.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
    const firstLine = () => toggle.evaluate((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      return range.getClientRects()[0]!.left;
    });
    const initialLeft = await firstLine();
    await toggle.press("Enter");
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    await expect(toggle).toBeFocused();
    expect(await firstLine()).toBeCloseTo(initialLeft, 1);
    const clearance = await toggle.evaluate((el) => {
      const style = getComputedStyle(el);
      const inset = -parseFloat(style.outlineOffset);
      return Math.min(parseFloat(style.paddingLeft), parseFloat(style.paddingRight)) - inset;
    });
    expect(clearance).toBeGreaterThan(0);
    await expect(list.getByRole("listitem").first().getByRole("img", { name: "Done" })).toBeVisible();
    expect(await content.evaluate((el) => el.clientHeight > 20 && el.scrollWidth <= el.clientWidth)).toBe(true);
    expect(await list.evaluate((el) => el.clientHeight <= 180 && el.scrollWidth <= el.clientWidth)).toBe(true);
    await toggle.press("Space");
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await toggle.tap();
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    await toggle.focus();
    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(toggle).toHaveCount(0);
    await expect(head).toBeFocused();
    await expect(list.getByText(title, { exact: true })).toBeVisible();
    await page.setViewportSize({ width: 390, height: 900 });
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    const composer = page.getByRole("textbox", { name: /^Message/ });
    await composer.focus();
    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(toggle).toHaveCount(0);
    await expect(composer).toBeFocused();
  });
});

test("a short phone keeps the whole plan count, chat and draft reachable", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 568 });
  await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
  const { pill, head } = await expectCleanPill(page, "3 done · 1 active · 6 pending");
  const composer = page.getByRole("textbox", { name: /^Message/ });
  await composer.fill("Keep this draft");
  const progress = head.locator(".crew-todo-progress");
  await expect(progress).toBeVisible();
  await expect(progress).toHaveText("3 done · 1 active · 6 pending");
  expect(await progress.evaluate((el) => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight)).toBe(true);
  const last = pill.getByRole("listitem").last();
  await last.scrollIntoViewIfNeeded();
  await expect(last).toBeInViewport();
  await expect(head).toBeInViewport({ ratio: 1 });
  await expect(composer).toBeInViewport({ ratio: 1 });
  expect(await page.locator(".transcript").evaluate((el) => el.clientHeight)).toBeGreaterThanOrEqual(120);
  await head.click();
  await expect(composer).toHaveValue("Keep this draft");
});
