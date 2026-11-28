import { expect, test } from "@playwright/test";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H10: browser profiles from Settings › Browser against a real `orbynd`: New profile (and the service's own sentence for a bad
 * name), Rename, Clear… and Delete… each behind a confirmation, and the Browser panel's Profile choice listing what exists.
 * Not reached: a profile held open by a live Browser tab (it needs a running browser engine, which the Linux box refuses to
 * drive for this spec).
 */

let service: Service;
let projectId = "";
interface Profile { id: string; name: string; in_use: boolean }

test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true })); });
test.afterAll(() => service.stop());

test("named profiles are made, renamed, cleared and deleted, and the Browser panel offers them", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${service.page}#/settings/browser`);
  const settings = page.getByRole("region", { name: "Settings" });
  await expect(settings.getByText("No profiles yet")).toBeVisible({ timeout: 30_000 });

  // A bad name gets the service's own words and makes nothing.
  await settings.getByRole("button", { name: "New profile" }).click();
  await settings.getByLabel("Profile name").fill("   ");
  await settings.getByRole("button", { name: "Create" }).click();
  await expect(settings.getByRole("alert").first()).toBeVisible();
  expect(await service.api<Profile[]>("GET", "/api/browser-profiles")).toEqual([]);

  await settings.getByLabel("Profile name").fill("Work sign-in");
  await settings.getByRole("button", { name: "Create" }).click();
  const row = settings.getByRole("row").filter({ hasText: "Work sign-in" });
  await expect(row).toBeVisible();
  await expect(row.getByText("Not open")).toBeVisible();
  const [made] = await service.api<Profile[]>("GET", "/api/browser-profiles");
  expect(made.name).toBe("Work sign-in");

  // The Browser panel's Profile choice offers it.
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Profile pick" });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await openPanelTab(page, "Browser");
  await expect(page.getByLabel("Profile", { exact: true }).locator("option", { hasText: "Work sign-in" })).toHaveCount(1, { timeout: 30_000 });

  // Rename keeps the profile (same id) under its new name.
  await page.goto(`${service.page}#/settings/browser`);
  await settings.getByRole("button", { name: "Rename Work sign-in…" }).click();
  const rename = page.getByRole("dialog");
  await rename.getByLabel("Profile name").fill("Personal");
  await rename.getByRole("button", { name: "Save" }).click();
  await expect(settings.getByRole("row").filter({ hasText: "Personal" })).toBeVisible();
  const [renamed] = await service.api<Profile[]>("GET", "/api/browser-profiles");
  expect(renamed).toMatchObject({ id: made.id, name: "Personal" });

  // Clear asks first (Cancel focused) and keeps the profile and its name.
  await settings.getByRole("button", { name: "Clear Personal…" }).click();
  const clear = page.getByRole("dialog", { name: "Clear the profile Personal?" });
  await expect(clear.getByRole("button", { name: "Cancel" })).toBeFocused();
  await clear.getByRole("button", { name: "Cancel" }).click();
  await settings.getByRole("button", { name: "Clear Personal…" }).click();
  await page.getByRole("dialog", { name: "Clear the profile Personal?" }).getByRole("button", { name: "Clear profile" }).click();
  await expect(page.getByText("Cleared the profile Personal.")).toBeVisible();
  expect((await service.api<Profile[]>("GET", "/api/browser-profiles")).map((p) => p.name)).toEqual(["Personal"]);

  // Delete removes it from the list and from disk.
  await settings.getByRole("button", { name: "Delete Personal…" }).click();
  await page.getByRole("dialog", { name: "Delete the profile Personal?" }).getByRole("button", { name: "Delete profile" }).click();
  await expect(page.getByText("Deleted the profile Personal.")).toBeVisible();
  await expect(settings.getByText("No profiles yet")).toBeVisible();
  expect(await service.api<Profile[]>("GET", "/api/browser-profiles")).toEqual([]);
});
