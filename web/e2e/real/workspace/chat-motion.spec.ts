import { expect, test } from "@playwright/test";
import { send, startProject, threadIdOf } from "../service";

test("the active face follows real work and respects a change to reduced motion", async ({ page }, info) => {
  test.setTimeout(90_000);
  const { service, projectId } = await startProject({ scenes: true, builtUi: true });
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ reducedMotion: "no-preference" });
    await page.goto(`${service.page}#/new/${projectId}`);
    await send(page, "[scene:stream] Follow the active job");
    await expect(page).toHaveURL(/#\/threads\//);
    const id = threadIdOf(page);
    const face = page.locator(".composer .bf-root[data-role='chief_of_staff']");
    await page.getByRole("button", { name: "Composer actions" }).click();
    await expect(page.getByRole("menu", { name: "Composer actions" })).toBeVisible();
    await expect(page.locator(".live-work .run-status")).toBeVisible();
    await expect(page.locator(".live-work .bf-root")).toHaveCount(0);
    await expect(face).toHaveAttribute("data-state", "working");
    await expect(face).toHaveAccessibleName("Chief of Staff");
    await expect(page.locator(".composer-chief")).toHaveAttribute("title", "Chief of Staff");
    await expect(face).toHaveCount(1);
    await expect(face).toBeVisible();
    const running = () => face.evaluate(node => node.getAnimations({ subtree: true })
      .filter(animation => animation.playState === "running").length);
    await expect.poll(running).toBeGreaterThan(0);
    await page.screenshot({ path: info.outputPath("chat-working.png") });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(running).toBe(0);
    await expect(face).toBeVisible();
    await service.api("PUT", "/api/preferences", { values: { default_theme: "light" } });
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await page.screenshot({ path: info.outputPath("chat-light.png") });
    const modes = page.getByRole("group", { name: "Workspace mode" });
    const message = page.getByRole("textbox", { name: /^Message/ });
    await message.fill("Do not send this draft");
    await modes.getByRole("button", { name: "Code", exact: true }).click();
    await expect(page.locator(".transcript, .composer, .live-work, .bf-root")).toHaveCount(0);
    await modes.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(message).toHaveValue("Do not send this draft");
    await expect.poll(async () => (await service.api<{ active_run: unknown }>("GET", `/api/threads/${id}`)).active_run,
      { timeout: 60_000 }).toBeNull();
    await expect(face).toHaveAttribute("data-state", "idle");
    await expect(page.locator(".live-work")).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("chat-settled.png") });
  } finally {
    await service.stop();
  }
});
