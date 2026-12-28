import { expect, test } from "@playwright/test";
import { send, startProject, threadIdOf } from "../service";

test("the active face follows real work and respects a change to reduced motion", async ({ page }, info) => {
  test.setTimeout(90_000);
  const { service, projectId } = await startProject({ scenes: true, builtUi: true });
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ reducedMotion: "no-preference" });
    await page.goto(`${service.page}#/new/${projectId}`);
    await send(page, "[scene:live] Follow the active job");
    await expect(page).toHaveURL(/#\/threads\//);
    const id = threadIdOf(page);
    // The thread route can be ready while the scripted engine is still starting.
    const active = async () => (await service.api<{ active_run: { id: string; state: string } | null }>(
      "GET", `/api/threads/${id}`,
    )).active_run;
    await expect.poll(async () => (await active())?.state).toBe("running");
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
    const dock = page.locator(".ide-thread-pane");
    await expect(dock.getByRole("textbox", { name: /^Message/ })).toHaveValue("Do not send this draft");
    await page.getByRole("button", { name: "Hide Chat pane" }).click();
    await expect(dock).toHaveAttribute("hidden", "");
    await expect(dock).toHaveAttribute("inert", "");
    await expect(page.locator(".transcript:visible, .composer:visible, .live-work:visible, .bf-root:visible")).toHaveCount(0);
    await modes.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(message).toHaveValue("Do not send this draft");
    // The live scene holds until interrupted, independent of how long the UI checks take.
    const activeRun = await active();
    if (!activeRun) throw new Error("The held run ended before cancellation");
    await service.api("POST", `/api/runs/${activeRun.id}/cancel`, {});
    await expect.poll(active, { timeout: 60_000 }).toBeNull();
    await page.getByRole("button", { name: "Composer actions" }).click();
    await expect(face).toHaveAttribute("data-state", "idle");
    await expect(page.locator(".live-work")).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("chat-settled.png") });
  } finally {
    await service.stop();
  }
});
