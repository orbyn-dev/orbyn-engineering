import { expect, test } from "@playwright/test";

test("resume the first unread file, then return to the same PR queue", async ({ page }) => {
  await page.goto("/__mock/scenario/pulls-resume");
  await page.goto("/#/pulls");
  await page.getByRole("button", { name: "More review options" }).click();
  await page.getByRole("menuitem", { name: "Table view" }).click();
  await page.getByRole("button", { name: "Review requested", exact: true }).click();
  const row = page.locator(".pull-open").filter({ hasText: "Return to the page people came from" });
  await row.press("Enter");
  await page.getByRole("tab", { name: /^Files changed/ }).click();
  await page.getByRole("button", { name: "Continue review" }).press("Enter");
  await expect(page.locator(".pull-files .native-disclosure-trigger").filter({ hasText: "auth/redirect.test.ts" })).toBeFocused();
  await expect(page.getByRole("checkbox", { name: "Viewed auth/redirect.test.ts" })).not.toBeChecked();
  await page.goBack();
  await expect(row).toBeFocused();
  await expect(page.getByRole("button", { name: "Review requested", exact: true })).toHaveAttribute("aria-pressed", "true");
});

test("review linked work and cancel an editable investigation without sending it", async ({ page }) => {
  await page.goto("/__mock/scenario/issue-triage");
  await page.goto("/#/issues");
  const issue = page.getByRole("button", { name: "Login sends people back to /home" });
  await expect(page.getByRole("group", { name: "Linked threads" }).getByRole("link")).toHaveCount(2);
  await issue.press("Enter");
  await page.getByRole("button", { name: "Start a thread", exact: true }).click();
  const dialog = page.getByRole("dialog");
  const linked = dialog.getByRole("link", { name: "Open thread" });
  await expect(linked).toHaveCount(2);
  await expect(linked.nth(1)).toHaveAttribute("href", "#/threads/t-tools");
  await linked.nth(1).focus();
  await expect(linked.nth(1)).toBeFocused();
  await dialog.getByRole("checkbox", { name: "Investigation brief" }).check();
  const message = dialog.getByLabel("First message");
  await expect(message).toHaveValue(/How to verify the fix/);
  await expect(message).not.toHaveValue(/After sign-in/);
  await message.fill("Reproduce on a fresh project");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await page.goBack();
  await expect(issue).toBeFocused();
});

test("Issues opens directly into the filtered desktop queue and safely replaces delayed detail", async ({ page }, info) => {
  await page.setViewportSize({ width: 1440, height: 820 });
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  await page.route("**/api/issues/item?*", async (route) => {
    if (new URL(route.request().url()).searchParams.get("key") === "409") await gate;
    await route.continue();
  });
  await page.goto("/__mock/scenario/issue-triage?to=/%23/issues");
  const rail = page.getByRole("region", { name: "Issues list" });
  const detail = page.getByRole("region", { name: "Issue details" });
  const first = rail.getByRole("button", { name: /Login sends/ });
  await expect(first).toHaveAttribute("aria-current", "true");
  await expect(detail.getByRole("heading", { name: /Login sends/ })).toBeVisible();
  await expect(rail.locator(".iss-open[aria-current=true]")).toHaveCount(1);
  expect((await rail.locator(".iss-toolbar").boundingBox())!.height).toBeLessThan(135);
  await page.screenshot({ path: info.outputPath("desktop-issues.png") });
  const filter = rail.getByRole("searchbox");
  await filter.fill("picker");
  await expect(rail.locator(".iss-open")).toHaveCount(2);
  await expect(detail.getByRole("heading", { name: "Issue #409" })).toBeVisible();
  await expect(detail.getByRole("link", { name: "Open on GitHub" })).toHaveCount(0);
  await rail.getByRole("button", { name: /Icon picker search/ }).click();
  await expect(detail.getByRole("heading", { name: /Icon picker search/ })).toBeVisible();
  release();
  await expect(detail.getByRole("link", { name: "Open on Linear" })).toHaveAttribute("href", /ORB-91/);
  await expect(filter).toHaveValue("picker");
  for (const width of [1440, 1160]) {
    await page.setViewportSize({ width, height: 820 });
    const left = await rail.boundingBox();
    const right = await detail.boundingBox();
    expect(left!.x + left!.width).toBeLessThanOrEqual(right!.x + 1);
    expect(left!.width).toBeGreaterThanOrEqual(228);
    for (const pane of [rail, detail, rail.locator(".iss-table")]) {
      expect(await pane.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    }
  }
  await page.setViewportSize({ width: 390, height: 820 });
  await expect(rail).toHaveCount(0);
  await expect(page.getByRole("heading", { name: /Icon picker search/ })).toBeVisible();
  await page.getByRole("link", { name: "Back to Issues" }).click();
  await expect(page.getByRole("searchbox", { name: "Search issues" })).toHaveValue("picker");
  await expect(page.locator(".iss-open")).toHaveCount(2);
  await page.setViewportSize({ width: 900, height: 760 });
  for (const row of await page.locator(".iss-rows .iss-sub, .iss-rows .iss-open").all()) {
    expect(await row.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
  }
});

test("a reordered issue list keeps the automatic detail mounted", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 820 });
  await page.goto("/__mock/scenario/issue-triage?to=/%23/issues");
  const rail = page.getByRole("region", { name: "Issues list" });
  const current = rail.getByRole("button", { name: /Login sends/ });
  const heading = page.getByRole("region", { name: "Issue details" }).getByRole("heading", { name: /Login sends/ });
  await expect(heading).toBeVisible();
  await heading.evaluate((el) => el.setAttribute("data-before", "true"));
  await page.route((url) => url.pathname === "/api/issues", async (route) => {
    const response = await route.fetch();
    const data = await response.json();
    await route.fulfill({ response, json: { ...data, issues: data.issues.reverse() } });
  });
  await rail.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect(rail.locator(".iss-open").last()).toContainText("Login sends");
  await expect(current).toHaveAttribute("aria-current", "true");
  await expect(heading).toHaveAttribute("data-before", "true");
});

test("narrowing Issues keeps a full-size unbroken comment editable", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 860 });
  await page.goto("/__mock/scenario/issue-triage?to=/%23/issues/github/orbyn-dev%252Forbyn-engineering/412");
  const comment = page.getByRole("textbox", { name: "Comment" });
  const post = page.getByRole("button", { name: "Comment", exact: true });
  const rail = page.getByRole("region", { name: "Issues list" });
  await expect(rail).toBeVisible();
  const draft = "x".repeat(65_536);
  await comment.fill(draft);
  await expect(post).toBeEnabled();

  await page.setViewportSize({ width: 375, height: 860 });
  await expect(rail).toHaveCount(0);
  await expect(comment).toHaveValue(draft);
  await expect(comment).toHaveCSS("white-space", "pre-wrap");
  await expect(comment).toBeFocused();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(375);
  await page.keyboard.press("End");
  await page.keyboard.press("x");
  await expect(page.getByRole("alert").filter({ hasText: "The comment is over 64 KiB." })).toBeVisible();
  await expect(post).toBeDisabled();
});
