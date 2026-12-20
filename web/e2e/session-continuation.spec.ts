import { expect, test } from "@playwright/test";

test("a linked continuation preserves progress and the unsent source draft without running work", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/__mock/scenario/invoice-plan?to=/%23/threads/t-done");
  const writes: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() === "POST" && /\/(?:runs|continue|crew\/tasks|channel\/post)$/.test(path)) writes.push(path);
  });
  const message = page.getByRole("textbox", { name: /^Message/ });
  const draft = "Unsent question about the date format";
  await message.fill(draft);
  const open = page.getByRole("button", { name: "Thread menu", exact: true });
  const session = page.getByRole("dialog", { name: /.+/ }).filter({ has: page.getByLabel("Session metadata") });
  await open.click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  await session.getByRole("button", { name: "Continue in new session…" }).click();
  const preview = page.getByRole("dialog", { name: "Continue in new session" });
  await expect(preview).toContainText("Improve invoice exports · Revision 2");
  await expect(preview).toContainText("1 of 3 steps marked complete");
  await expect(preview).not.toContainText(draft);
  expect(writes).toEqual([]);
  await preview.getByRole("button", { name: "Create linked session" }).click();
  await expect(preview).toContainText("No work started");
  await expect(preview.getByRole("button", { name: "Done" })).toBeFocused();
  await expect(page).toHaveURL(/#\/threads\/t-done$/);
  await preview.getByRole("button", { name: "Open linked session" }).click();
  await expect(page).toHaveURL(/#\/threads\/t-\d+$/);
  await expect(message).toHaveValue("");
  await page.reload();
  await open.click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  await expect(session).toContainText("Current revision 1");
  await expect(session).toContainText("1 of 3 complete");
  await expect(session).toContainText("Continued from");
  await session.getByRole("button", { name: "Check invoice dates", exact: true }).click();
  await expect(page).toHaveURL(/#\/threads\/t-done$/);
  await expect(message).toHaveValue(draft);
  await open.click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  await expect(session).toContainText("Continued in");
  await expect(session.getByRole("button", { name: "Continue in new session…" })).toHaveCount(0);
  expect(writes).toEqual(["/api/threads/t-done/session-plan/continue"]);
});

test("a 375px continuation preview fits and Cancel restores focus without touching the draft or plan", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 740 });
  await page.goto("/__mock/scenario/invoice-plan?to=/%23/threads/t-done");
  const message = page.getByRole("textbox", { name: /^Message/ });
  const draft = "Keep this unsent invoice question";
  await message.fill(draft);
  const writes: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (["POST", "PUT", "PATCH", "DELETE"].includes(request.method()) &&
      /^\/api\/(?:threads(?:$|\/[^/]+\/(?:session-plan|runs|messages)(?:\/|$))|crew\/(?:tasks|threads\/[^/]+\/channel\/post))/.test(path)) {
      writes.push(request.method() + " " + path);
    }
  });
  await page.getByRole("button", { name: "Thread menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  const session = page.getByRole("dialog", { name: /.+/ }).filter({ has: page.getByLabel("Session metadata") });
  const trigger = session.getByRole("button", { name: "Continue in new session…", exact: true });
  await trigger.click();
  const preview = page.getByRole("dialog", { name: "Continue in new session", exact: true });
  const cancel = preview.getByRole("button", { name: "Cancel", exact: true });
  await expect(cancel).toBeFocused();
  await preview.getByText("Plan text and constraints", { exact: true }).click();
  await expect(preview.getByText("Keep the current CSV column order.", { exact: false })).toBeVisible();
  await expect(preview.getByRole("button", { name: "Create linked session" })).toBeInViewport();
  const clipping = await preview.evaluate((dialog) => {
    const boxes = [dialog, ...dialog.querySelectorAll(".dialog-head, .dialog-body, .dialog-foot, .sp-source, button")];
    return boxes.filter((box) => {
      const rect = box.getBoundingClientRect();
      return rect.left < -1 || rect.right > window.innerWidth + 1 || box.scrollWidth > box.clientWidth + 1;
    }).map((box) => box.className);
  });
  expect(clipping).toEqual([]);
  await cancel.click();
  await expect(preview).toBeHidden();
  await expect(trigger).toBeFocused();
  await expect(session).toContainText("Current revision 2");
  await page.keyboard.press("Escape");
  await expect(session).toBeHidden();
  await expect(message).toHaveValue(draft);
  await expect(page).toHaveURL(/#\/threads\/t-done$/);
  expect(writes).toEqual([]);
});

test("a refused continuation keeps keyboard focus in the preview without a second write", async ({ page, browserName }) => {
  await page.setViewportSize({ width: 375, height: 740 });
  await page.goto("/__mock/scenario/invoice-plan?to=/%23/threads/t-done");
  let attempts = 0;
  await page.route("**/session-plan/continue", async (route) => {
    attempts++;
    await route.fulfill({ status: 409, json: { code: "session_plan_conflict", message: "Changed" } });
  });
  await page.getByRole("button", { name: "Thread menu", exact: true }).press("Enter");
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).press("Enter");
  await page.getByRole("button", { name: "Continue in new session…" }).press("Enter");
  const preview = page.getByRole("dialog", { name: "Continue in new session", exact: true });
  const cancel = preview.getByRole("button", { name: "Cancel" });
  const create = preview.getByRole("button", { name: "Create linked session" });
  await expect(cancel).toBeFocused();
  // macOS WebKit uses Option+Tab to include buttons in keyboard navigation.
  await page.keyboard.press(browserName === "webkit" && process.platform === "darwin" ? "Alt+Tab" : "Tab");
  await expect(create).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(preview.getByRole("alert")).toContainText("The plan or linked session changed");
  await expect(create).toBeDisabled();
  await expect(cancel).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(preview).toBeHidden();
  await expect(page).toHaveURL(/#\/threads\/t-done$/);
  expect(attempts).toBe(1);
});
