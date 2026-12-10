import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * F68: the Issues page in a browser tab that has no desktop shell, against a real `orbynd` with `ORBYN_ISSUES=1`, a stand-in `gh`
 * and the production build of the web app (`builtUi: true`). Without a shell the page cannot send a Person-class key
 * (`canSendPersonKey()` is false), so the controls that need one must not be drawn. Nothing is mocked in the browser.
 *
 * Covered: the New issue control is absent from the list, the reaction bar's Add reaction control is absent from the issue page,
 * and the page still reads (list, issue, body, comments) and still offers Start a thread. The two writes that need the key are
 * not reachable from the page, so the browser sends neither `POST /api/issues/item/create` nor `POST /api/issues/item/react`.
 * Nothing here asserts whether the comment box, description pencil or pickers should be drawn.
 *
 * Not covered, and why: a write that fails on a refused key. `startProject` cannot enforce the person key (its own setup calls
 * need it, and `service.api` sends none), so a refused write would need a separate keyed service fixture; this spec does not
 * pin that behaviour. The page inside the desktop shell sends the key, and the other issues specs run with the dev key off.
 */

test.setTimeout(90_000);

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ forge: true, issues: true, fakeEngines: true, builtUi: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 1000 }));

test("with no desktop shell the New issue and Add reaction controls are not drawn, and the page still reads", async ({ page }) => {
  const sent: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() !== "GET" && path.startsWith("/api/issues/item/")) sent.push(`${request.method()} ${path}`);
  });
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
  expect(sent.filter((line) => /\/item\/(create|react)$/.test(line))).toEqual([]);
});
