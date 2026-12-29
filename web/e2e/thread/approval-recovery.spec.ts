import { expect, test } from "@playwright/test";

test("a lost approval reply cannot be reversed by a typed decline before checking status", async ({ page }) => {
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-site-approval");
  const writes: string[] = [];
  await page.route("**/api/approvals/*/decide", async (route) => {
    writes.push(route.request().postData()!);
    await route.abort("failed");
  });
  const allow = page.getByRole("button", { name: "Allow", exact: true });
  await allow.press("Enter");
  await expect(page.getByText("Decision not confirmed.")).toBeVisible();
  const draft = page.locator("textarea:visible").first();
  await draft.fill("No thanks");
  await draft.press("Enter");
  await expect(page.getByText("Check the decision status before sending. Your draft is kept.")).toBeVisible();
  await expect(draft).toHaveValue("No thanks");
  await page.getByRole("button", { name: "Check status" }).press("Enter");
  await expect(allow).toBeEnabled();
  await expect(draft).toHaveValue("No thanks");
  expect(writes).toHaveLength(1);
});

test("a typed decline keeps the card locked and draft intact through a lost reply", async ({ page }) => {
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-site-approval");
  const allow = page.getByRole("button", { name: "Allow", exact: true });
  await expect(allow).toBeEnabled();
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  const writes: boolean[] = [];
  await page.route("**/api/approvals/*/decide", async (route) => {
    writes.push(route.request().postDataJSON().allow);
    await held;
    await route.abort("failed");
  });
  const draft = page.locator("textarea:visible").first();
  await draft.fill("Try a safer command");
  await draft.press("Enter");
  await expect(allow).toBeDisabled();
  release();
  await expect(page.getByText("Decision not confirmed.", { exact: true })).toBeVisible();
  await expect(draft).toHaveValue("Try a safer command");
  await page.getByRole("button", { name: "Check status" }).click();
  await expect(allow).toBeEnabled();
  expect(writes).toEqual([false]);
});
