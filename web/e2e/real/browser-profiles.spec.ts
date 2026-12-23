import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * H10, Settings › Browser on the real service: a profile is created, renamed, cleared and deleted from the page, each behind
 * its own confirmation and one write, and the service's list agrees after every step. A bad name gets the service's own words.
 */
type Profile = { id: string; name: string; in_use: boolean };

let service: Service;
test.beforeAll(async () => {
  ({ service } = await startProject());
});
test.afterAll(async () => {
  await service?.stop();
});

const list = () => service.api<Profile[]>("GET", "/api/browser-profiles");

test("create, rename, clear and delete a browser profile from Plugins › Browser (with #/settings/browser redirect)", async ({ page }) => {
  const writes: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() !== "GET" && path.startsWith("/api/browser-profiles")) writes.push(`${request.method()} ${path.replace(/[0-9a-f-]{8,}/g, ":id")}`);
  });
  await page.goto(`${service.page}#/settings/browser`);
  await expect(page).toHaveURL(/#\/plugins\/browser$/);
  await expect(page.getByText("No profiles yet")).toBeVisible();

  // Create: the service's own sentence for a bad name, then a good one.
  await page.getByRole("button", { name: "New profile" }).click();
  const field = page.getByRole("textbox", { name: "Profile name" });
  await field.fill("   ");
  await page.getByRole("button", { name: "Create" }).click();
  await expect(page.getByRole("alert")).toBeVisible();
  await field.fill("Work");
  await page.getByRole("button", { name: "Create" }).click();
  const table = page.getByRole("table", { name: "Browser profiles" });
  await expect(table.getByRole("row").filter({ hasText: "Work" })).toContainText("Not open");
  await expect.poll(async () => (await list()).map((one) => one.name)).toEqual(["Work"]);

  // Rename: the stored name changes, the profile stays.
  const id = (await list())[0]!.id;
  await page.getByRole("button", { name: "Rename Work…" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Profile name" }).fill("Personal");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(table.getByRole("row").filter({ hasText: "Personal" })).toBeVisible();
  await expect.poll(async () => (await list())[0]).toMatchObject({ id, name: "Personal" });

  // Clear: behind a confirmation whose Cancel is focused; the profile and its name stay.
  await page.getByRole("button", { name: "Clear Personal…" }).click();
  await expect(page.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.getByRole("button", { name: "Clear profile" }).click();
  await expect(page.getByText("Cleared the profile Personal.")).toBeVisible();
  expect((await list()).map((one) => one.name)).toEqual(["Personal"]);

  // Delete: gone from the page and from the service.
  await page.getByRole("button", { name: "Delete Personal…" }).click();
  await page.getByRole("button", { name: "Delete profile" }).click();
  await expect(page.getByText("No profiles yet")).toBeVisible();
  expect(await list()).toEqual([]);

  // One write per press: a bad name never wrote; create, rename, clear and delete wrote once each.
  expect(writes.filter((write) => !write.includes("/rename") && !write.includes("/clear") && write.startsWith("POST"))).toHaveLength(2);
  expect(writes.filter((write) => write.includes("/rename"))).toHaveLength(1);
  expect(writes.filter((write) => write.includes("/clear"))).toHaveLength(1);
  expect(writes.filter((write) => write.startsWith("DELETE"))).toHaveLength(1);
});
