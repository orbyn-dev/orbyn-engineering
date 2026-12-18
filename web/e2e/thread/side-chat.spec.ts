import { expect, test } from "@playwright/test";

test("a side reply only changes the main draft when selected and never answers a pending approval", async ({ page }) => {
  await page.setViewportSize({ width: 1580, height: 960 });
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelOpen: true })));
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-approval");
  const main = page.locator("textarea").first();
  await main.fill("Keep my draft");
  const writes: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() === "POST" && /\/(runs|queue|steer|approvals|cancel)(\/|$)/.test(path)) writes.push(path);
  });
  const panel = page.getByRole("complementary", { name: "Thread context" });
  await panel.getByRole("button", { name: "Open a tab" }).click();
  await page.getByRole("menuitem", { name: /^Side chat/ }).click();
  await panel.getByRole("button", { name: "Start a side chat" }).click();
  const side = panel.locator("[data-side-chat]");
  const input = side.locator("textarea");
  const question = "What should I check before approving this change?";
  await input.fill(question);
  await input.press("Enter");
  await side.locator(".msg-assistant").last().hover();
  const add = side.getByRole("button", { name: "Add to main draft" });
  await expect(add).toBeVisible();
  await expect(main).toHaveValue("Keep my draft");
  await add.click();
  await expect(main).toHaveValue(/^Keep my draft\n\nFrom a side chat:\nThis is a/);
  await side.getByRole("button", { name: "Close Side chat" }).click();
  await panel.getByRole("group", { name: "Side chats" }).getByRole("button").first().click();
  await expect(side.getByText(question)).toBeVisible();
  await expect(page).toHaveURL(/#\/threads\/t-approval$/);
  await expect(page.getByRole("button", { name: "Allow", exact: true })).toBeVisible();
  expect(writes).toEqual([expect.stringMatching(/^\/api\/threads\/(?!t-approval\/)[^/]+\/runs$/)]);
});
