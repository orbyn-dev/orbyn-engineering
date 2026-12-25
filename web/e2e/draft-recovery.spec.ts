import { expect, test, type Page } from "@playwright/test";

test("eng2-draft-recovery: a full reload preserves the review guard and requests lost attachments", async ({ page }) => {
  await checkReload(page, false);
});

test("eng2-draft-recovery: missing project retry preserves the review guard and requests lost attachments", async ({ page }) => {
  await checkReload(page, true);
});

async function checkReload(page: Page, missingProject: boolean) {
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/new/p-app");
  const message = page.getByRole("textbox", { name: "Message", exact: true });
  await message.fill("Check the invoice fixture");
  await page.locator('input[type="file"][aria-label="Attach files"]').setInputFiles({
    name: "invoice.csv", mimeType: "text/csv", buffer: Buffer.from("amount\n10"),
  });
  let creates = 0;
  let runs = 0;
  page.on("request", (request) => {
    if (request.method() !== "POST") return;
    const path = new URL(request.url()).pathname;
    if (path === "/api/threads") creates++;
    if (/^\/api\/threads\/[^/]+\/runs$/.test(path)) runs++;
  });
  await page.route("**/api/threads/*/runs", (route) => route.fulfill({
    status: 503, json: { code: "unavailable", message: "Couldn’t confirm delivery." },
  }));
  const send = page.getByRole("button", { name: "Send", exact: true });
  const created = page.waitForResponse((response) =>
    response.request().method() === "POST" && new URL(response.url()).pathname === "/api/threads");
  await send.click();
  const { id } = await (await created).json();
  expect(id).toEqual(expect.any(String));
  const href = `#/threads/${id}`;
  const review = page.getByRole("link", { name: "Review thread" });
  await expect(review).toBeVisible();
  await expect(review).toHaveAttribute("href", href);
  if (missingProject) {
    await page.route("**/api/projects", async (route) => {
      const response = await route.fetch();
      await route.fulfill({ response, json: (await response.json()).filter((p: { id: string }) => p.id !== "p-app") });
    });
    await page.reload();
    await expect(page.getByRole("heading", { name: "Project unavailable" })).toBeVisible();
    await expect(review).toHaveAttribute("href", href);
    await expect(page.getByLabel("Choose a project", { exact: true })).toBeDisabled();
    await page.unroute("**/api/projects");
    await page.getByRole("button", { name: "Retry", exact: true }).click();
  } else {
    await page.reload();
  }
  await expect(message).toHaveValue("Check the invoice fixture");
  await expect(review).toHaveAttribute("href", href);
  await expect(page.getByText(/Attachments didn’t survive/)).toBeVisible();
  await expect(send).toBeDisabled();
  await page.getByRole("button", { name: "Allow a new thread" }).click();
  await expect(send).toBeDisabled();
  await page.getByRole("button", { name: "Continue without attachments" }).click();
  await expect(send).toBeEnabled();
  expect(creates).toBe(1);
  expect(runs).toBe(1);
}

test("storage full on attachment warns immediately and keeps the draft in memory", async ({ page }) => {
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/new/p-app");
  const message = page.getByRole("textbox", { name: "Message", exact: true });
  await message.fill("Check the invoice fixture");
  await page.evaluate(() => {
    const save = Storage.prototype.setItem;
    Storage.prototype.setItem = function(key, value) {
      if (key.startsWith("orbyn.draft-recovery.")) throw new DOMException("Full", "QuotaExceededError");
      save.call(this, key, value);
    };
  });
  await page.locator('input[type="file"][aria-label="Attach files"]').setInputFiles({
    name: "invoice.csv", mimeType: "text/csv", buffer: Buffer.from("amount\n10"),
  });
  await expect(page.getByText(/Recovery is unavailable/)).toBeVisible();
  await expect(message).toHaveValue("Check the invoice fixture");
  await expect(page.getByText("invoice.csv", { exact: true })).toBeVisible();
});
