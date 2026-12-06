import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * Settings › Crew › Execution profiles against a real orbynd (#1024: no profiles screen had a real-service browser spec).
 * Starting from a built-in saves a copy through `POST /api/profiles`, a rename goes through `PATCH`, and Delete asks first and
 * then removes it; the service's own list agrees after every step.
 */
type Profile = { id: string; name: string; builtin: boolean };
type ProfileList = { profiles: Profile[] };

let service: Service;
test.beforeAll(async () => {
  ({ service } = await startProject({ crewPreview: true, fakeEngines: true }));
});
test.afterAll(async () => {
  await service?.stop();
});

const saved = async () => (await service.api<ProfileList>("GET", "/api/profiles")).profiles.filter((one) => !one.builtin);

test("duplicate a built-in, rename the copy and delete it from the profiles list", async ({ page }) => {
  test.setTimeout(90_000);
  const region = page.getByRole("region", { name: "Execution profiles" });
  const writes: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() !== "GET" && path.startsWith("/api/profiles") && !path.endsWith("/check")) writes.push(`${request.method()} ${path.replace(/[0-9a-z]{20,}/g, ":id")}`);
  });
  await page.goto(`${service.page}#/settings/crew`);
  // No saved profile yet: the built-ins are offered as starting points, and the empty state has no list.
  await expect(page.getByText("No profiles yet")).toBeVisible({ timeout: 30_000 });
  expect(await saved()).toEqual([]);
  await page.getByRole("button", { name: "Start from Careful" }).click();
  await page.getByRole("textbox", { name: "Name", exact: true }).fill("Mine");
  await region.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("status").filter({ hasText: "Saved Mine." })).toBeVisible();
  await expect.poll(async () => (await saved()).map((one) => one.name)).toEqual(["Mine"]);

  // A built-in is read-only: only Duplicate is offered.
  const list = page.getByRole("list", { name: "Profiles" });
  await list.getByRole("listitem").filter({ hasText: "Built-in" }).first().getByRole("button", { name: /^Actions for/ }).click();
  await expect(page.getByRole("menuitem", { name: "Edit" })).toHaveCount(0);
  await expect(page.getByRole("menuitem", { name: "Duplicate" })).toBeVisible();
  await page.keyboard.press("Escape");

  // Rename through Edit.
  await list.getByRole("button", { name: "Actions for Mine" }).click();
  await page.getByRole("menuitem", { name: "Edit" }).click();
  await page.getByRole("textbox", { name: "Name", exact: true }).fill("Mine renamed");
  await region.getByRole("button", { name: "Save", exact: true }).click();
  await expect.poll(async () => (await saved()).map((one) => one.name)).toEqual(["Mine renamed"]);

  // Delete asks first; Cancel changes nothing, Delete removes it.
  await list.getByRole("button", { name: "Actions for Mine renamed" }).click();
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("button", { name: "Cancel" }).click();
  expect(await saved()).toHaveLength(1);
  await list.getByRole("button", { name: "Actions for Mine renamed" }).click();
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
  await expect(region.getByText("Deleted Mine renamed.")).toBeVisible();
  expect(await saved()).toEqual([]);
  expect(writes).toEqual(["POST /api/profiles", "PATCH /api/profiles/:id", "DELETE /api/profiles/:id"]);
});
