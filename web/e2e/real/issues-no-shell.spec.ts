import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * F68: the Issues page in a browser tab that has no desktop shell, against a real `orbynd` with `ORBYN_ISSUES=1`, a stand-in `gh`
 * and the production build of the web app (`builtUi: true`) with the service enforcing the person key. Without a shell the page cannot
 * send a Person-class key (`canSendPersonKey()` is false), so the controls that need one must not be drawn.
 *
 * Covered: the New issue control is absent from the list, the reaction bar's Add reaction control is absent from the issue page,
 * and the page still reads (list, issue, body, comments). A write from a control that is drawn anyway (the comment box) is not
 * accepted: the page shows a failure that says nothing changed, keeps the typed draft, the issue gains no comment, and the tracker
 * (the stand-in) is never asked to post one. Nothing here asserts which status or code the service answers with, nor that the comment
 * box should or should not be drawn.
 *
 * Not covered: the same page inside the desktop shell (it sends the key; the other issues specs run with the dev key off).
 */

test.setTimeout(90_000);

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ forge: true, issues: true, fakeEngines: true, builtUi: true, enforcePersonKey: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" }).catch(() => undefined);
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 1000 }));

test("with no desktop shell the New issue and Add reaction controls are not drawn, and the page still reads", async ({ page }) => {
  await page.goto(`${service.page}#/issues`);
  await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
  // The tracker is already connected through the stand-in gh, or this page would offer to connect one instead of a list.
  await expect(page.locator(".iss-rows > li")).toHaveCount(2, { timeout: 30_000 });
  await expect(page.getByRole("button", { name: "New issue", exact: true })).toHaveCount(0);

  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".iss-body").first()).toContainText("The queue stalls when the worker restarts.");
  await expect(page.getByText("I can reproduce it.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Add reaction" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Start a thread from this issue" })).toBeVisible();
});

test("a comment the service does not accept shows a failure that says nothing changed, keeps the draft and posts nothing", async ({ page }) => {
  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  const form = page.getByRole("form", { name: "Comment" });
  await expect(form).toBeVisible();
  const box = form.getByRole("textbox", { name: "Comment" });
  const draft = "This must not be posted.";
  await box.fill(draft);
  const before = service.ghCalls().length;
  const answered = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/issues/item/comment");
  await form.getByRole("button", { name: "Comment", exact: true }).click();
  expect((await answered).ok()).toBe(false);

  await expect(form.getByRole("alert")).toContainText("Nothing changed.");
  await expect(box).toHaveValue(draft);
  await expect(page.getByText(draft, { exact: true })).toHaveCount(0);
  // Nothing reached the tracker, and a fresh read of the issue has no new comment.
  expect(service.ghCalls().slice(before).filter((call) => call.join(" ").includes("comment"))).toEqual([]);
  const detail = await service.api<{ comments: { body: string }[] }>("GET", "/api/issues/item?tracker=github&scope=o%2Fr&key=7");
  expect(detail.comments.map((comment) => comment.body)).toEqual(["I can reproduce it."]);
});
