import { expect, test } from "@playwright/test";

test("eng2-draft-recovery: a full reload preserves the review guard and requests lost attachments", async ({ page }) => {
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/new/p-app");
  const message = page.getByRole("textbox", { name: "Message", exact: true });
  await message.fill("Check the invoice fixture");
  await page.locator('input[type="file"][aria-label="Attach files"]').setInputFiles({
    name: "invoice.csv", mimeType: "text/csv", buffer: Buffer.from("amount\n10"),
  });
  let creates = 0;
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === "/api/threads") creates++;
  });
  await page.route("**/api/threads/*/runs", (route) => route.fulfill({
    status: 503, json: { code: "unavailable", message: "Couldn’t confirm delivery." },
  }));
  const send = page.getByRole("button", { name: "Send", exact: true });
  await send.click();
  const review = page.getByRole("link", { name: "Review thread" });
  await expect(review).toBeVisible();
  const href = await review.getAttribute("href");
  await page.reload();
  await expect(review).toHaveAttribute("href", href!);
  await expect(message).toHaveValue("Check the invoice fixture");
  await expect(page.getByText(/Attachments didn’t survive/)).toBeVisible();
  await expect(send).toBeDisabled();
  await page.getByRole("button", { name: "Allow a new thread" }).click();
  await expect(send).toBeDisabled();
  await page.getByRole("button", { name: "Continue without attachments" }).click();
  await expect(send).toBeEnabled();
  expect(creates).toBe(1);
});
