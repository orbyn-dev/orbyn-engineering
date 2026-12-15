import { expect, test, type Locator } from "@playwright/test";

const action = "Revise plan from message";
const path = "/api/threads/t-done/session-plan";
const source = "Check the invoice dates and verify the exported CSV.";
const proposal = "Compare the exported dates with local time on both sides of midnight.";
const draft = "Unsent question about tax invoices";

async function fits(dialog: Locator) {
  const clipped = await dialog.evaluate((root) => {
    const boxes = [root, ...root.querySelectorAll(".dialog-body, .dialog-foot, select, textarea, button")];
    return boxes.filter((box) => {
      const rect = box.getBoundingClientRect();
      return rect.left < -1 || rect.right > innerWidth + 1 || box.scrollWidth > box.clientWidth + 1;
    }).map((box) => box.className || box.tagName);
  });
  expect(clipped).toEqual([]);
}

for (const width of [375, 1280]) {
  test(`Revise a single check from chat without sending or replacing the composer at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/__mock/scenario/invoice-plan?to=/%23/threads/t-done");
    const writes: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url()).pathname;
      if (["POST", "PUT", "PATCH", "DELETE"].includes(request.method()) &&
        /^\/api\/(?:threads(?:$|\/[^/]+\/(?:session-plan|runs|messages|rewind)(?:\/|$))|crew\/(?:tasks|threads\/[^/]+\/channel\/post))/.test(url)) {
        writes.push(request.method() + " " + url);
      }
    });
    const composer = page.getByRole("textbox", { name: /^Message/ });
    await composer.fill(draft);
    const opener = page.getByRole("button", { name: action, exact: true });
    await expect(opener).toHaveCount(1);
    await expect(page.locator(".msg-assistant").getByRole("button", { name: action })).toHaveCount(0);
    const correction = page.getByRole("dialog", { name: action, exact: true });
    const step = correction.getByLabel("Plan step");
    const proposed = correction.getByRole("textbox", { name: "Proposed acceptance check" });
    const review = correction.getByRole("button", { name: "Review revision" });
    for (const cancel of [true, false]) {
      await opener.focus();
      await expect(opener).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(step).toHaveText("Choose a step");
      await expect(review).toBeDisabled();
      await step.focus();
      await page.keyboard.press("ArrowDown");
      await page.keyboard.press("End");
      await page.keyboard.press("ArrowUp");
      await page.keyboard.press("Enter");
      await expect(step).toHaveText("2. Resolve two failed date edits");
      await expect(proposed).toHaveValue(source);
      await proposed.fill(proposal);
      await expect(review).toBeEnabled();
      await fits(correction);
      expect(writes).toEqual([]);
      if (cancel) {
        await page.keyboard.press("Escape");
        await expect(correction).toBeHidden();
        await expect(opener).toBeFocused();
        await expect(composer).toHaveValue(draft);
      } else await review.press("Enter");
    }
    const editor = page.getByRole("dialog", { name: "Revise plan", exact: true });
    const impact = editor.getByRole("region", { name: "Affected steps" });
    await expect(impact).toContainText("Affected steps · 1");
    await expect(impact).toContainText("Step 2 · Resolve two failed date edits");
    await expect(impact).toContainText(proposal);
    await fits(editor);
    expect(writes).toEqual([]);
    await editor.getByRole("button", { name: "Save revision" }).press("Enter");
    await expect(page.getByText("Revision 3 saved", { exact: true })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(composer).toHaveValue(draft);
    await expect(page).toHaveURL(/#\/threads\/t-done$/);
    await page.reload();
    await expect(composer).toHaveValue(draft);
    await opener.press("Enter");
    await step.click();
    await page.getByRole("option", { name: "2. Resolve two failed date edits", exact: true }).click();
    await expect(correction).toContainText(proposal);
    await expect(proposed).toHaveValue(source);
    await correction.getByRole("button", { name: "Cancel" }).press("Enter");
    const saved = await (await page.request.get(path)).json();
    expect(saved.revision).toBe(3);
    expect(saved.plan.steps.map((item: { acceptance?: string }) => item.acceptance)).toEqual([undefined, proposal, undefined]);
    expect(writes).toEqual(["POST " + path]);
  });
}
