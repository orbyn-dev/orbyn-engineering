import { expect, test } from "@playwright/test";

const path = "/api/threads/t-done/session-plan";
const steps = [
  { id: "dates", title: "Check invoice dates", completed: true, acceptance: "Check UTC", evidence: "PRIVATE previous check" },
  { id: "export", title: "Export CSV", completed: true, depends_on: ["dates"] },
  { id: "verify", title: "Verify download", completed: true, depends_on: ["export"] },
  { id: "docs", title: "Read docs", completed: true, evidence: "PRIVATE independent" },
];

for (const width of [375, 1280]) {
  test(`Reopen affected steps only after explicit review and save at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    const seed = await page.request.post(path, { data: {
      expected_revision: 0, plan: { id: "", title: "Invoice exports", markdown: "Review CSV.", constraints: "", steps },
    } });
    expect(seed.status()).toBe(200);
    const writes: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url()).pathname;
      if (["POST", "PUT", "PATCH", "DELETE"].includes(request.method()) &&
        /^\/api\/(?:threads(?:$|\/[^/]+\/(?:session-plan|runs|messages)(?:\/|$))|crew\/(?:tasks|threads\/[^/]+\/channel\/post))/.test(url)) {
        writes.push(request.method() + " " + url);
      }
    });
    const open = async () => {
      if (width === 375) {
        await page.getByRole("button", { name: "Thread menu", exact: true }).click();
        await page.getByRole("menuitem", { name: "Session", exact: true }).click();
      } else await page.getByRole("button", { name: "Session", exact: true }).click();
    };
    const session = page.getByRole("dialog", { name: /.+/ }).filter({ has: page.getByLabel("Session metadata") });
    const edit = page.getByRole("dialog", { name: "Revise plan", exact: true });
    const revise = session.getByRole("button", { name: "Revise plan", exact: true });
    const save = edit.getByRole("button", { name: "Save revision" });
    const impact = edit.getByRole("region", { name: "Affected steps" });
    const reopen = impact.getByRole("button", { name: "Reopen affected steps" });
    const done = (step: number) => edit.getByRole("checkbox", { name: "Complete step " + step, exact: true });
    const updated = "Use local time at midnight. " + "x".repeat(1400);
    await open();
    for (const action of ["Cancel", "Save"]) {
      await revise.press("Enter");
      await expect(impact).toHaveCount(0);
      for (const n of [1, 2, 3, 4]) await expect(done(n)).toBeChecked();
      await edit.getByRole("button", { name: "Check and evidence for step 1" }).press("Enter");
      const check = edit.getByLabel("Acceptance check", { exact: true });
      await expect(check).toHaveValue("Check UTC");
      await check.fill(updated);
      await expect(impact).toContainText("Affected steps · 3");
      await expect(impact).toContainText("Check UTC");
      await expect(impact).toContainText(updated);
      await expect(impact).not.toContainText(/PRIVATE|Read docs/);
      const comparison = impact.getByText("Proposed acceptance check", { exact: true }).locator("..");
      await expect(comparison).toContainText(updated);
      const size = await comparison.evaluate((box) => ({
        height: box.clientHeight, clippedX: box.scrollWidth - box.clientWidth, clippedY: box.scrollHeight - box.clientHeight,
      }));
      // The entire criterion wraps inside the editor’s scroll area, including past the usual source preview limit.
      expect(size.height).toBeGreaterThan(820 * 0.36);
      expect(size.clippedX).toBeLessThanOrEqual(1);
      expect(size.clippedY).toBeLessThanOrEqual(1);
      const dependents = impact.getByRole("list", { name: "Dependent steps" });
      await expect(dependents).toContainText("Step 2 · Export CSV");
      await expect(dependents).toContainText("Step 3 · Verify download");
      await expect(save).toBeDisabled();
      await reopen.focus();
      await expect(reopen).toBeFocused();
      const overflow = await edit.evaluate((dialog) => [dialog, ...dialog.querySelectorAll(
        '.dialog-body, .dialog-foot, [aria-label="Affected steps"], [aria-label="Affected steps"] li',
      )].filter((el) => el.scrollWidth > el.clientWidth + 1).map((el) => el.className || el.tagName));
      expect(overflow).toEqual([]);
      await page.keyboard.press(width === 375 ? "Space" : "Enter");
      await expect(impact).toBeFocused();
      await expect(reopen).toBeDisabled();
      for (const n of [1, 2, 3]) await expect(done(n)).not.toBeChecked();
      await expect(done(4)).toBeChecked();
      await expect(save).toBeEnabled();
      expect(writes).toEqual([]);
      if (action === "Cancel") {
        await edit.getByRole("button", { name: "Cancel", exact: true }).press("Enter");
        await expect(session).toContainText("4 of 4 complete");
        expect(await (await page.request.get(path)).json()).toMatchObject({ revision: 1, plan: { steps } });
      } else await save.press("Enter");
    }
    await expect(session).toContainText("Revision 2 saved");
    await page.reload();
    await open();
    await expect(session).toContainText("Current revision 2");
    await expect(session).toContainText("1 of 4 complete");
    await revise.press("Enter");
    for (const n of [1, 2, 3]) await expect(done(n)).not.toBeChecked();
    await expect(done(4)).toBeChecked();
    await expect(impact).toHaveCount(0);
    await edit.getByRole("button", { name: "Check and evidence for step 1" }).press("Enter");
    await expect(edit.getByLabel("Acceptance check", { exact: true })).toHaveValue(updated);
    await expect(edit.getByLabel("Evidence note", { exact: true })).toHaveValue("");
    expect(writes).toEqual(["POST " + path]);
  });
}
