import { expect, test } from "@playwright/test";
import { send, settled, startProject, threadIdOf, type Service } from "../service";

test.describe("ADE <-> IDE mode (unavailable by default)", () => {
  let service: Service;

  test.beforeAll(async () => {
    ({ service } = await startProject({ fakeEngines: true }));
  });

  test.afterAll(async () => {
    await service?.stop();
  });

  test("clicking IDE shows unavailable fallback notice and Return to ADE dismisses it with no horizontal overflow", async ({ page }) => {
    test.setTimeout(60_000);
    await page.setViewportSize({ width: 600, height: 800 });
    await page.goto(`${service.page}#/`);

    const group = page.getByRole("group", { name: "Workspace mode" });
    await expect(group).toBeVisible({ timeout: 30_000 });
    await expect(group).not.toContainText("⌘");

    await group.getByRole("button", { name: "IDE", exact: true }).click();

    const notice = page.locator(".ide-fallback-notice");
    await expect(notice).toBeVisible();
    await expect(notice).toContainText(
      "IDE mode needs the Orbyn desktop IDE shell. Your ADE workspace stays ready here.",
    );

    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth > window.innerWidth,
    );
    expect(overflow).toBe(false);

    await notice.getByRole("button", { name: "Return to ADE", exact: true }).click();
    await expect(notice).toHaveCount(0);
    await expect(group.getByRole("button", { name: "ADE", exact: true })).toHaveAttribute("aria-pressed", "true");
  });
});

test.describe("ADE <-> IDE mode (ORBYN_IDE_MODE=1)", () => {
  let service: Service;
  let projectId = "";

  test.beforeAll(async () => {
    ({ service, projectId } = await startProject({
      fakeEngines: true,
      env: { ORBYN_IDE_MODE: "1" },
    }));
  });

  test.afterAll(async () => {
    await service?.stop();
  });

  test("switches to docked live thread without reload, receives selection handoff chip, and expands back to ADE", async ({ page }) => {
    test.setTimeout(90_000);
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto(`${service.page}#/new/${projectId}`);

    await send(page, "hello from ade");
    await expect(page).toHaveURL(/#\/threads\//, { timeout: 30_000 });
    const threadId = threadIdOf(page);
    await settled(service, threadId);

    // Stamp the window so any full page reload would clear it.
    await page.evaluate(() => {
      (window as unknown as { __ideStayLive?: boolean }).__ideStayLive = true;
    });

    const group = page.getByRole("group", { name: "Workspace mode" });
    await expect(group).toBeVisible();
    await group.getByRole("button", { name: "IDE", exact: true }).click();

    const shell = page.locator(".shell");
    await expect(shell).toHaveAttribute("data-ide-dock", "true");
    expect(
      await page.evaluate(() => (window as unknown as { __ideStayLive?: boolean }).__ideStayLive),
    ).toBe(true);

    // Handoff a code selection from the IDE shell into the live docked thread.
    await service.api("POST", "/api/ide/handoff", {
      thread_id: threadId,
      project_id: projectId,
      path: "src/rounding.rs",
      line: 42,
      end_line: 48,
      excerpt: "pub fn round_half_even(x: f64) -> f64 { x.round() }",
      language: "rust",
      diagnostic: "check negative zero handling",
      prompt: null,
    });

    const chipList = page.getByRole("list", { name: "Context chips", exact: true });
    await expect(chipList).toBeVisible({ timeout: 15_000 });
    await expect(chipList).toContainText("src/rounding.rs");

    // Expand back to ADE mode without reloading.
    await page.getByRole("button", { name: "Expand to ADE", exact: true }).click();
    await expect(shell).not.toHaveAttribute("data-ide-dock", "true");
    await expect(group.getByRole("button", { name: "ADE", exact: true })).toHaveAttribute("aria-pressed", "true");
    expect(
      await page.evaluate(() => (window as unknown as { __ideStayLive?: boolean }).__ideStayLive),
    ).toBe(true);
  });
});
