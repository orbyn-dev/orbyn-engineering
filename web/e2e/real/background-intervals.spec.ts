import { expect, test, type Locator, type Page } from "@playwright/test";
import type { ScopedPreferencesResult } from "../../src/generated/ScopedPreferencesResult";
import type { ShellStatus } from "../../src/generated/ShellStatus";
import { startProject, type Service } from "./service";

/**
 * K26: Settings › General background activity profile and typed interval controls
 * against the real `orbynd` service and a real browser.
 *
 * The 1-minute minimum background loop period is not waited out here; this covers the
 * Settings › General controls, `GET /api/shell` profile reporting, client-side min-1
 * clamping and empty/non-number recovery, `PUT /api/settings/preferences` persistence,
 * `Reset` inheritance, and server refusal of below-minimum values.
 */

const KEYS = [
  "background_activity_profile",
  "automatic_git_fetch_minutes",
  "provider_health_refresh_minutes",
] as const;

type SettingKey = (typeof KEYS)[number];

const ACTIVITY = "Activity profile";
const GIT = "Git fetch interval";
const HEALTH = "Provider health interval";
const CADENCE = "Saver waits 3 times longer, Performance half as long, never under one minute.";
const PAGE_READY = 30_000;

type PreferenceWrite = {
  scope: unknown;
  membership_version: string;
  if_match: Record<string, string>;
  edits: Record<string, { op: string; value?: unknown }>;
};

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ fakeEngines: true }));
});

test.afterAll(async () => {
  await service?.stop();
});

const queryBackground = () =>
  service.api<ScopedPreferencesResult>("POST", "/api/settings/preferences/query", {
    scope: {},
    keys: [...KEYS],
  });

async function resetBackgroundPreferences() {
  const current = await queryBackground();
  await service.api("PUT", "/api/settings/preferences", {
    scope: {},
    membership_version: current.catalog.version,
    if_match: Object.fromEntries(current.rows.map((row) => [row.key, row.revision])),
    edits: Object.fromEntries(current.rows.map((row) => [row.key, { op: "inherit" }])),
  });
}

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await resetBackgroundPreferences();
});

function recordPreferenceWrites(page: Page) {
  const writes: PreferenceWrite[] = [];
  page.on("request", (request) => {
    if (request.method() !== "PUT") return;
    if (new URL(request.url()).pathname !== "/api/settings/preferences") return;
    writes.push(request.postDataJSON() as PreferenceWrite);
  });
  return writes;
}

const waitForPreferenceWrite = (page: Page) =>
  page.waitForResponse(
    (response) =>
      response.request().method() === "PUT" &&
      new URL(response.url()).pathname === "/api/settings/preferences",
    { timeout: PAGE_READY },
  );

const profileGroup = (page: Page) => page.getByRole("radiogroup", { name: ACTIVITY, exact: true });
const profileRadio = (page: Page, name: "Balanced" | "Saver" | "Performance") =>
  profileGroup(page).getByRole("radio", { name, exact: true });
const intervalField = (page: Page, name: string) => page.getByRole("spinbutton", { name, exact: true });
const resetButton = (page: Page, title: string) =>
  page.getByRole("button", { name: `Reset ${title} to default`, exact: true });
const rowOf = (page: Page, title: string) =>
  page.locator(".setting-line").filter({ has: page.locator(".setting-line-title", { hasText: title }) });

async function openGeneral(page: Page) {
  await page.goto(`${service.page}#/settings/general`);
  await page.locator(".settings-main").getByRole("button", { name: /^Advanced/ }).click();
  await expect(profileGroup(page)).toBeVisible({ timeout: PAGE_READY });
  await expect(intervalField(page, GIT)).toBeVisible();
  await expect(intervalField(page, HEALTH)).toBeVisible();
}

async function reloadGeneral(page: Page) {
  await page.reload();
  await page.locator(".settings-main").getByRole("button", { name: /^Advanced/ }).click();
}

async function storedRow(key: SettingKey) {
  const result = await queryBackground();
  const row = result.rows.find((entry) => entry.key === key);
  if (!row) throw new Error(`Missing preference row for ${key}`);
  return row;
}

async function commitInterval(page: Page, field: Locator, text: string) {
  const saved = waitForPreferenceWrite(page);
  await field.fill(text);
  await field.blur();
  expect((await saved).status()).toBe(200);
}

test("choosing Activity profile shows the cadence hint, reveals Reset, reports through /api/shell, and persists across reload", async ({
  page,
}) => {
  const writes = recordPreferenceWrites(page);
  await openGeneral(page);

  await expect(profileRadio(page, "Balanced")).toBeChecked();
  await expect(profileRadio(page, "Saver")).not.toBeChecked();
  await expect(profileRadio(page, "Performance")).not.toBeChecked();
  await expect(page.getByText(CADENCE, { exact: true })).toBeVisible();
  await expect(resetButton(page, ACTIVITY)).toHaveCount(0);
  await expect(intervalField(page, GIT)).toHaveValue("5");
  await expect(intervalField(page, HEALTH)).toHaveValue("5");

  const saverWrite = waitForPreferenceWrite(page);
  await profileRadio(page, "Saver").click();
  expect((await saverWrite).status()).toBe(200);

  await expect(profileRadio(page, "Saver")).toBeChecked();
  await expect(resetButton(page, ACTIVITY)).toBeVisible();
  await expect(page.getByText(CADENCE, { exact: true })).toBeVisible();
  // Interval rows hold the stored minutes rather than multiplying by 3 in the UI.
  await expect(intervalField(page, GIT)).toHaveValue("5");
  await expect(intervalField(page, HEALTH)).toHaveValue("5");

  expect(writes).toHaveLength(1);
  expect(writes[0]!.edits).toEqual({
    background_activity_profile: { op: "set", value: "saver" },
  });
  expect((await service.api<ShellStatus>("GET", "/api/shell")).background).toEqual({
    paused: false,
    rule: null,
    profile: "saver",
  });

  await reloadGeneral(page);
  await expect(profileRadio(page, "Saver")).toBeChecked({ timeout: PAGE_READY });
  await expect(resetButton(page, ACTIVITY)).toBeVisible();
  await expect(page.getByText(CADENCE, { exact: true })).toBeVisible();
  await expect(intervalField(page, GIT)).toHaveValue("5");
  await expect(intervalField(page, HEALTH)).toHaveValue("5");

  const perfWrite = waitForPreferenceWrite(page);
  await profileRadio(page, "Performance").click();
  expect((await perfWrite).status()).toBe(200);

  await expect(profileRadio(page, "Performance")).toBeChecked();
  await expect(resetButton(page, ACTIVITY)).toBeVisible();
  expect((await service.api<ShellStatus>("GET", "/api/shell")).background.profile).toBe("performance");

  await reloadGeneral(page);
  await expect(profileRadio(page, "Performance")).toBeChecked({ timeout: PAGE_READY });
  await expect(resetButton(page, ACTIVITY)).toBeVisible();

  const balancedWrite = waitForPreferenceWrite(page);
  await profileRadio(page, "Balanced").click();
  expect((await balancedWrite).status()).toBe(200);
  await expect(profileRadio(page, "Balanced")).toBeChecked();
  expect((await service.api<ShellStatus>("GET", "/api/shell")).background.profile).toBe("balanced");

  const resetWrite = waitForPreferenceWrite(page);
  await resetButton(page, ACTIVITY).click();
  expect((await resetWrite).status()).toBe(200);
  await expect(resetButton(page, ACTIVITY)).toHaveCount(0);
  expect((await storedRow("background_activity_profile")).environment.source).toBe("default");

  await reloadGeneral(page);
  await expect(profileRadio(page, "Balanced")).toBeChecked({ timeout: PAGE_READY });
  await expect(resetButton(page, ACTIVITY)).toHaveCount(0);
});

test("typed Git fetch and Provider health intervals write once per row, keep stored values under Saver, persist, and Reset restores defaults", async ({
  page,
}) => {
  await openGeneral(page);
  const writes = recordPreferenceWrites(page);

  const saverWrite = waitForPreferenceWrite(page);
  await profileRadio(page, "Saver").click();
  expect((await saverWrite).status()).toBe(200);
  await expect(resetButton(page, ACTIVITY)).toBeVisible();

  await commitInterval(page, intervalField(page, GIT), "12");
  await expect(resetButton(page, GIT)).toBeVisible();
  await commitInterval(page, intervalField(page, HEALTH), "30");
  await expect(resetButton(page, HEALTH)).toBeVisible();

  expect(writes.map((write) => write.edits)).toEqual([
    { background_activity_profile: { op: "set", value: "saver" } },
    { automatic_git_fetch_minutes: { op: "set", value: 12 } },
    { provider_health_refresh_minutes: { op: "set", value: 30 } },
  ]);

  expect((await storedRow("automatic_git_fetch_minutes")).value).toBe(12);
  expect((await storedRow("provider_health_refresh_minutes")).value).toBe(30);

  await reloadGeneral(page);
  await expect(profileRadio(page, "Saver")).toBeChecked({ timeout: PAGE_READY });
  await expect(page.getByText(CADENCE, { exact: true })).toBeVisible();
  await expect(intervalField(page, GIT)).toHaveValue("12");
  await expect(intervalField(page, HEALTH)).toHaveValue("30");
  await expect(resetButton(page, ACTIVITY)).toBeVisible();
  await expect(resetButton(page, GIT)).toBeVisible();
  await expect(resetButton(page, HEALTH)).toBeVisible();

  for (const [title, key] of [
    [GIT, "automatic_git_fetch_minutes"],
    [HEALTH, "provider_health_refresh_minutes"],
    [ACTIVITY, "background_activity_profile"],
  ] as const) {
    const resetWrite = waitForPreferenceWrite(page);
    await resetButton(page, title).click();
    expect((await resetWrite).status()).toBe(200);
    await expect(resetButton(page, title)).toHaveCount(0);
    expect((await storedRow(key)).environment.source).toBe("default");
  }

  await expect(profileRadio(page, "Balanced")).toBeChecked();
  await expect(intervalField(page, GIT)).toHaveValue("5");
  await expect(intervalField(page, HEALTH)).toHaveValue("5");

  await reloadGeneral(page);
  await expect(profileRadio(page, "Balanced")).toBeChecked({ timeout: PAGE_READY });
  await expect(intervalField(page, GIT)).toHaveValue("5");
  await expect(intervalField(page, HEALTH)).toHaveValue("5");
  await expect(resetButton(page, ACTIVITY)).toHaveCount(0);
  await expect(resetButton(page, GIT)).toHaveCount(0);
  await expect(resetButton(page, HEALTH)).toHaveCount(0);
});

test("0 and below-minimum inputs clamp to 1 before writing, while non-number and emptied fields send nothing and restore stored values", async ({
  page,
}) => {
  await openGeneral(page);
  const writes = recordPreferenceWrites(page);
  const git = intervalField(page, GIT);
  const health = intervalField(page, HEALTH);

  // Non-number input ("e" leaves number input invalid/empty) and emptying both restore 5 with no request.
  await git.selectText();
  await git.press("e");
  await git.blur();
  await expect(git).toHaveValue("5");

  await health.fill("");
  await health.blur();
  await expect(health).toHaveValue("5");

  expect(writes).toEqual([]);
  expect((await storedRow("automatic_git_fetch_minutes")).environment.source).toBe("default");
  expect((await storedRow("provider_health_refresh_minutes")).environment.source).toBe("default");

  await commitInterval(page, git, "-5");
  await expect(git).toHaveValue("1");
  await expect(resetButton(page, GIT)).toBeVisible();

  await commitInterval(page, health, "0");
  await expect(health).toHaveValue("1");
  await expect(resetButton(page, HEALTH)).toBeVisible();

  expect(writes.map((write) => write.edits)).toEqual([
    { automatic_git_fetch_minutes: { op: "set", value: 1 } },
    { provider_health_refresh_minutes: { op: "set", value: 1 } },
  ]);

  await reloadGeneral(page);
  await expect(intervalField(page, GIT)).toHaveValue("1", { timeout: PAGE_READY });
  await expect(intervalField(page, HEALTH)).toHaveValue("1");
});

test("the service refuses below-minimum intervals and surfaces a failed write on the failing row without overwriting", async ({
  page,
}) => {
  const current = await queryBackground();
  const gitRow = current.rows.find((entry) => entry.key === "automatic_git_fetch_minutes")!;
  const healthRow = current.rows.find((entry) => entry.key === "provider_health_refresh_minutes")!;

  for (const [key, revision, bad, expectedError] of [
    ["automatic_git_fetch_minutes", gitRow.revision, 0, "The shortest background interval is 1 minute."],
    ["provider_health_refresh_minutes", healthRow.revision, 0, "The shortest background interval is 1 minute."],
    ["automatic_git_fetch_minutes", gitRow.revision, -5, "That is not a valid value for automatic_git_fetch_minutes."],
  ] as const) {
    const refusal = await service
      .api("PUT", "/api/settings/preferences", {
        scope: {},
        membership_version: current.catalog.version,
        if_match: { [key]: revision },
        edits: { [key]: { op: "set", value: bad } },
      })
      .then(
        () => {
          throw new Error(`Expected ${key}=${bad} to be refused.`);
        },
        (error: Error) => error.message,
      );
    expect(refusal).toContain("400");
    expect(refusal).toContain(expectedError);
  }
  expect((await storedRow("automatic_git_fetch_minutes")).value).toBe(5);
  expect((await storedRow("provider_health_refresh_minutes")).value).toBe(5);

  // Stale revision conflict from real `orbynd` renders the alert on the failing row and keeps the stored 8.
  await openGeneral(page);
  await expect(intervalField(page, GIT)).toHaveValue("5");
  await service.api("PUT", "/api/settings/preferences", {
    scope: {},
    membership_version: current.catalog.version,
    if_match: { automatic_git_fetch_minutes: gitRow.revision },
    edits: { automatic_git_fetch_minutes: { op: "set", value: 8 } },
  });

  const conflict = waitForPreferenceWrite(page);
  await intervalField(page, GIT).fill("15");
  await intervalField(page, GIT).blur();
  expect((await conflict).status()).toBe(409);

  await expect(rowOf(page, GIT).getByRole("alert")).toBeVisible();
  await expect(rowOf(page, HEALTH).getByRole("alert")).toHaveCount(0);
  expect((await storedRow("automatic_git_fetch_minutes")).value).toBe(8);
});
