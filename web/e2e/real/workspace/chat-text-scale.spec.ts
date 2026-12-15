import { expect, test } from "@playwright/test";
import { send, settled, startProject, threadIdOf } from "../service";

test("at 200% chat text, long messages wrap and the draft remains usable on desktop and phone", async ({ page }) => {
  test.setTimeout(90_000);
  const { service, projectId } = await startProject({ fakeEngines: true, builtUi: true });
  try {
    await page.goto(`${service.page}#/new/${projectId}`);
    const prompt = "Check this build identifier before publishing the release notes. " + "a1b2c3d4".repeat(16);
    await send(page, prompt);
    await expect(page).toHaveURL(/#\/threads\//);
    await settled(service, threadIdOf(page));
    const log = page.getByRole("log", { name: "Thread messages" });
    const bubble = log.getByText(prompt, { exact: true });
    const reply = log.locator(".msg-assistant .md").last();
    const field = page.getByRole("textbox", { name: /^Message/ });
    await expect(bubble).toBeVisible();
    await expect(reply).toContainText(/\w/);
    const draft = "Keep my draft while I check the identifier.";
    await field.fill(draft);
    // Stress the same text token used by the transcript and composer, without scaling the viewport.
    const size = await bubble.evaluate(node => parseFloat(getComputedStyle(node).fontSize));
    await page.addStyleTag({ content: `:root { --chat-size: ${size * 2}px !important; }` });
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      for (const element of [bubble, reply, field]) {
        await expect(element).toHaveCSS("font-size", `${size * 2}px`);
        await expect.poll(() => element.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
      }
      await expect(field).toHaveValue(draft);
      await expect(field).toBeInViewport({ ratio: 1 });
      await expect(page.getByRole("button", { name: "Send", exact: true })).toBeInViewport({ ratio: 1 });
      await expect.poll(() => log.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    }
    await field.press("End");
    await field.press("!");
    await expect(field).toHaveValue(draft + "!");
  } finally {
    await service.stop();
  }
});
