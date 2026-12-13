import { readFile } from "node:fs/promises";
import { expect, test } from "@playwright/test";

for (const width of [375, 1160]) {
  test(`eng2-plan-draft: a private file round trip leaves the saved revision unchanged at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 780 });
    await page.goto("/__mock/scenario/invoice-plan?to=/%23/threads/t-done");
    if (width === 375) {
      await page.getByRole("button", { name: "Thread menu", exact: true }).click();
      await page.getByRole("menuitem", { name: "Session", exact: true }).click();
    } else await page.getByRole("button", { name: "Session", exact: true }).click();
    await page.getByRole("button", { name: "Revise plan", exact: true }).click();
    const editor = page.getByRole("dialog", { name: "Revise plan", exact: true });
    const writes: string[] = [];
    page.on("request", (request) => {
      if (request.method() === "POST" && /\/(session-plan|runs|continue|crew\/tasks|channel\/post)$/.test(new URL(request.url()).pathname)) {
        writes.push(request.url());
      }
    });
    const title = editor.getByLabel("Title", { exact: true });
    await title.fill("");
    await expect(editor.getByText(/contains plaintext/)).toBeVisible();
    await expect(editor.getByRole("button", { name: "Save revision" })).toBeDisabled();
    const saving = page.waitForEvent("download");
    await editor.getByRole("button", { name: "Save draft file" }).click();
    const download = await saving;
    expect(download.suggestedFilename()).toBe("session-plan-draft.json");
    const buffer = await readFile(await download.path());
    const draft = JSON.parse(buffer.toString("utf8"));
    expect(draft).toMatchObject({ origin: new URL(page.url()).origin, threadId: "t-done", revision: 2, plan: { title: "" } });
    expect(draft.plan.steps.map((step: { id: string }) => step.id)).toEqual(["columns", "dates", "verify"]);
    await title.fill("Keep this until I confirm");
    const upload = async (bytes: Buffer) => {
      const picker = page.waitForEvent("filechooser");
      await editor.getByRole("button", { name: "Open draft file" }).click();
      await (await picker).setFiles({ name: download.suggestedFilename(), mimeType: "application/json", buffer: bytes });
    };
    const review = page.getByRole("dialog", { name: "Review draft file", exact: true });
    await upload(buffer);
    await review.getByRole("button", { name: "Cancel" }).click();
    await expect(title).toHaveValue("Keep this until I confirm");
    await upload(buffer);
    await review.getByRole("button", { name: "Replace editor contents" }).click();
    await expect(title).toHaveValue("");
    draft.revision = 1;
    draft.plan.title = "Improve invoice exports";
    draft.plan.steps.pop();
    draft.plan.steps[0].completed = false;
    draft.plan.steps[0].title = "Changed requirement";
    draft.plan.steps[1].completed = true;
    await upload(Buffer.from(JSON.stringify(draft)));
    await expect(review).toContainText("This draft is based on revision 1. The saved plan is at revision 2.");
    const columns = await review.locator(".sp-pair").evaluate((node) => getComputedStyle(node).gridTemplateColumns.split(" ").length);
    expect(columns).toBe(width === 375 ? 1 : 2);
    expect(await review.locator(".dialog-body").evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    await review.getByRole("button", { name: "Replace editor contents" }).click();
    await expect(editor.getByLabel("Complete step 1")).toBeChecked();
    await expect(editor.getByLabel("Step 1", { exact: true })).toHaveValue("Check column order");
    await expect(editor.getByLabel("Complete step 2")).not.toBeChecked();
    await expect(editor.getByLabel("Step 3", { exact: true })).toHaveValue("Verify the download");
    expect(writes).toEqual([]);
    await editor.getByRole("button", { name: "Cancel" }).click();
    await expect(page.getByRole("dialog", { name: "Session plan", exact: true })).toContainText("Current revision 2");
  });
}
