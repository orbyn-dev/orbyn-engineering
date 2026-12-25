import { expect, test, type Page } from "@playwright/test";
import type { ScopedPreferencesResult } from "../../src/generated/ScopedPreferencesResult";
import type { ShellStatus } from "../../src/generated/ShellStatus";
import { startProject, type Service } from "./service";

/**
 * K26: Settings › General Activity profile and background interval preference contracts
 * against the real `orbynd` service and a real browser.
 */

const KEYS = [
  "background_activity_profile",
  "automatic_git_fetch_minutes",
  "provider_health_refresh_minutes",
] as const;

type SettingKey = (typeof KEYS)[number];

const ACTIVITY = "Activity profile";
const CADENCE = "Balances refresh speed and battery use.";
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
const resetButton = (page: Page, title: string) =>
  page.getByRole("button", { name: `Reset ${title} to default`, exact: true });
const rowOf = (page: Page, title: string) =>
  page.locator(".setting-line").filter({ has: page.locator(".setting-line-title", { hasText: title }) });

async function openGeneral(page: Page) {
  await page.goto(`${service.page}#/settings/general`);
  await expect(profileGroup(page)).toBeVisible({ timeout: PAGE_READY });
}

async function storedRow(key: SettingKey) {
  const result = await queryBackground();
  const row = result.rows.find((entry) => entry.key === key);
  if (!row) throw new Error(`Missing preference row for ${key}`);
  return row;
}

test("choosing Activity profile shows the concise description, reveals Reset, reports through /api/shell, and persists across reload", async ({
  page,
}) => {
  const writes = recordPreferenceWrites(page);
  await openGeneral(page);

  await expect(profileRadio(page, "Balanced")).toBeChecked();
  await expect(profileRadio(page, "Saver")).not.toBeChecked();
  await expect(profileRadio(page, "Performance")).not.toBeChecked();
  await expect(rowOf(page, ACTIVITY).getByText(CADENCE)).toBeVisible();
  await expect(resetButton(page, ACTIVITY)).toHaveCount(0);
  await expect(page.getByRole("spinbutton", { name: "Git fetch interval", exact: true })).toHaveCount(0);
  await expect(page.getByRole("spinbutton", { name: "Provider health interval", exact: true })).toHaveCount(0);

  const saverWrite = waitForPreferenceWrite(page);
  await profileRadio(page, "Saver").click();
  expect((await saverWrite).status()).toBe(200);

  await expect(profileRadio(page, "Saver")).toBeChecked();
  await expect(resetButton(page, ACTIVITY)).toBeVisible();
  await expect(rowOf(page, ACTIVITY).getByText(CADENCE)).toBeVisible();

  expect(writes).toHaveLength(1);
  expect(writes[0]!.edits).toEqual({
    background_activity_profile: { op: "set", value: "saver" },
  });
  expect((await service.api<ShellStatus>("GET", "/api/shell")).background).toEqual({
    paused: false,
    rule: null,
    profile: "saver",
  });

  await page.reload();
  await expect(profileRadio(page, "Saver")).toBeChecked({ timeout: PAGE_READY });
  await expect(resetButton(page, ACTIVITY)).toBeVisible();
  await expect(rowOf(page, ACTIVITY).getByText(CADENCE)).toBeVisible();

  const perfWrite = waitForPreferenceWrite(page);
  await profileRadio(page, "Performance").click();
  expect((await perfWrite).status()).toBe(200);

  await expect(profileRadio(page, "Performance")).toBeChecked();
  await expect(resetButton(page, ACTIVITY)).toBeVisible();
  expect((await service.api<ShellStatus>("GET", "/api/shell")).background.profile).toBe("performance");

  await page.reload();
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

  await page.reload();
  await expect(profileRadio(page, "Balanced")).toBeChecked({ timeout: PAGE_READY });
  await expect(resetButton(page, ACTIVITY)).toHaveCount(0);
});

test("the service refuses below-minimum intervals and surfaces a stale-revision conflict on Activity profile", async ({
  page,
}) => {
  const current = await queryBackground();
  const gitRow = current.rows.find((entry) => entry.key === "automatic_git_fetch_minutes")!;
  const healthRow = current.rows.find((entry) => entry.key === "provider_health_refresh_minutes")!;
  const profileRow = current.rows.find((entry) => entry.key === "background_activity_profile")!;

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

  // Stale revision conflict from real `orbynd` renders the alert on the failing row and keeps the stored value.
  await openGeneral(page);
  await expect(profileRadio(page, "Balanced")).toBeChecked();
  await service.api("PUT", "/api/settings/preferences", {
    scope: {},
    membership_version: current.catalog.version,
    if_match: { background_activity_profile: profileRow.revision },
    edits: { background_activity_profile: { op: "set", value: "performance" } },
  });

  const conflict = waitForPreferenceWrite(page);
  await profileRadio(page, "Saver").click();
  expect((await conflict).status()).toBe(409);

  await expect(rowOf(page, ACTIVITY).getByRole("alert")).toBeVisible();
  expect((await storedRow("background_activity_profile")).value).toBe("performance");
});
