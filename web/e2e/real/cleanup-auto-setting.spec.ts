import { expect, test, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * The "Run automatically" cleanup cadence on Settings > Maintenance. The
 * maintenance select writes through the scoped preferences PUT, which merges
 * the storage_cleanup object server-side.
 *
 * The hourly schedule itself is not run: the service offers no hook to shorten
 * the hour. This covers only the setting, its persistence and its validation.
 */

type Row = { key: string; value: unknown };
type PreferenceWrite = { path: string; body: Record<string, unknown> };

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ fakeEngines: true }));
});
test.afterAll(async () => {
  await service.stop();
});

/** The environment storage_cleanup object, or {} when the service has no row yet. */
async function cleanupRules() {
  const rows = await service.api<Row[]>("GET", "/api/preferences");
  const value = rows.find((entry) => entry.key === "storage_cleanup")?.value;
  return (value !== null && typeof value === "object" && !Array.isArray(value) ? value : {}) as Record<string, unknown>;
}

/** Records every preference PUT the page makes, including the one under test. */
function recordWrites(page: Page) {
  const writes: PreferenceWrite[] = [];
  page.on("request", (request) => {
    if (request.method() !== "PUT") return;
    const path = new URL(request.url()).pathname;
    if (!path.endsWith("/preferences")) return;
    writes.push({ path, body: request.postDataJSON() as Record<string, unknown> });
  });
  return writes;
}

const auto = (page: Page) => page.getByRole("button", { name: "Run automatically", exact: true });
const cadence = (page: Page) => page.getByRole("listbox", { name: "Run automatically", exact: true });

async function expectSavedCadence(page: Page, label: string) {
  await expect(auto(page)).toHaveText(label);
  await auto(page).click();
  await expect(cadence(page).getByRole("option", { selected: true })).toHaveText(label);
}

test("Off by default, Every 7 days saves and survives a reload", async ({ page }) => {
  const fresh = await cleanupRules();
  expect("auto_every_days" in fresh).toBe(false);
  // Another saved rule must remain when the cadence is set.
  await service.api("PUT", "/api/preferences", { values: { storage_cleanup: { logs_after_days: 5 } } });

  const writes = recordWrites(page);
  await page.goto(`${service.page}#/settings/maintenance`);
  const select = auto(page);
  await expect(select).toBeEnabled();
  await expect(select).toHaveText("Off");
  await select.click();
  await expect(cadence(page).getByRole("option")).toHaveText(["Off", "Every 1 day", "Every 3 days", "Every 7 days", "Every 14 days", "Every 30 days"]);

  await cadence(page).getByRole("option", { name: "Every 7 days", exact: true }).click();
  await expect.poll(async () => (await cleanupRules()).auto_every_days).toBe(7);
  expect(await cleanupRules()).toEqual({ logs_after_days: 5, auto_every_days: 7 });
  expect(writes).toHaveLength(1);
  expect(writes[0]!).toMatchObject({
    path: "/api/settings/preferences",
    body: {
      scope: {},
      membership_version: expect.any(String),
      if_match: { storage_cleanup: expect.any(String) },
      edits: { storage_cleanup: { op: "set", value: { auto_every_days: 7 } } },
    },
  });

  await page.reload();
  await expectSavedCadence(page, "Every 7 days");
});

test("Off clears the cadence, keeps the other rules and survives a reload", async ({ page }) => {
  // The previous test leaves Every 7 days; seed it so this test can also run alone.
  await service.api("PUT", "/api/preferences", { values: { storage_cleanup: { logs_after_days: 5, auto_every_days: 7 } } });
  const writes = recordWrites(page);
  await page.goto(`${service.page}#/settings/maintenance`);
  const select = auto(page);
  await expect(select).toHaveText("Every 7 days");
  await select.click();
  await cadence(page).getByRole("option", { name: "Off", exact: true }).click();
  await expect.poll(async () => (await cleanupRules()).auto_every_days).toBeNull();
  expect(await cleanupRules()).toEqual({ logs_after_days: 5, auto_every_days: null });
  expect(writes).toHaveLength(1);
  expect(writes[0]!.body).toMatchObject({ edits: { storage_cleanup: { op: "set", value: { auto_every_days: null } } } });

  await page.reload();
  await expectSavedCadence(page, "Off");
});

test("the service refuses an out-of-range value and keeps the stored object", async () => {
  await service.api("PUT", "/api/preferences", { values: { storage_cleanup: { logs_after_days: 5, auto_every_days: 7 } } });
  const before = await cleanupRules();
  for (const days of [0, 91]) {
    try {
      await service.api("PUT", "/api/preferences", { values: { storage_cleanup: { auto_every_days: days } } });
      throw new Error(`The service accepted auto_every_days ${days}.`);
    } catch (error) {
      const text = String(error);
      expect(text).toContain("400");
      expect(text).toContain("That is not a valid value for storage_cleanup.");
    }
  }
  expect(await cleanupRules()).toEqual(before);
});
