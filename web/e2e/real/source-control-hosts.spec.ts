import { expect, test, type Page, type Request } from "@playwright/test";
import type { ForgeStatus } from "../../src/generated/ForgeStatus";
import { startProject, type Service } from "./service";

/**
 * F3 (web half): Settings › Source control › Hosts against a real `orbynd` and the stand-in `gh`. The stand-in makes the
 * GitHub row Signed in; each on host has a More menu ("Turn off", "Rescan"), and a turned-off host is the quieter Off row
 * with its Off chip and a Turn on button. Turning a host off or on is one scoped-preferences write of the global
 * `disabled_source_control_hosts` list: scope, membership_version, if_match revision and a set edit. There is no confirm
 * and no toast; the row is the feedback, and the service's own reads agree before and after a reload. A host's Rescan runs
 * the whole scan (there is no per-host rescan route), so it sends one `/api/forges?rescan=true` read and no write.
 *
 * The three tests continue one flow (off, then on, then rescan), so they run serially.
 */

const WINDOW = { width: 1500, height: 1000 };
const HOSTS_KEY = "disabled_source_control_hosts";

interface PreferenceWrite {
  scope: Record<string, unknown>;
  membership_version: string;
  if_match: Record<string, string>;
  edits: Record<string, { op: string; value: unknown }>;
}

interface Recorder {
  writes: PreferenceWrite[];
  rescans: Request[];
  stop(): void;
}

let service: Service;

test.describe.configure({ mode: "serial" });

test.beforeAll(async () => {
  ({ service } = await startProject({ forge: true, issues: true }));
});
test.afterAll(() => service.stop());
test.beforeEach(async ({ page }) => {
  await page.setViewportSize(WINDOW);
});

const hosts = (page: Page) => page.getByRole("table", { name: "Hosts" });
const github = (page: Page) => hosts(page).getByRole("row").filter({ hasText: "GitHub" });

const isWrite = (request: Request) =>
  request.method() === "PUT" && new URL(request.url()).pathname === "/api/settings/preferences";

/** The scan route behind the More menu's Rescan (and the header's): `listForges` asks for a real rescan. */
const isRescan = (request: Request) => {
  const url = new URL(request.url());
  return request.method() === "GET" && url.pathname === "/api/forges" && url.searchParams.get("rescan") === "true";
};

function record(page: Page): Recorder {
  const writes: PreferenceWrite[] = [];
  const rescans: Request[] = [];
  const listener = (request: Request) => {
    if (isWrite(request)) writes.push(request.postDataJSON() as PreferenceWrite);
    if (isRescan(request)) rescans.push(request);
  };
  page.on("request", listener);
  return { writes, rescans, stop: () => page.off("request", listener) };
}

/** Opens the section and waits for the stand-in `gh` scan: every row arrives with the first `forges` read. */
async function openHosts(page: Page) {
  await page.goto(`${service.page}#/settings/source-control?tab=forges`);
  await expect(github(page)).toBeVisible({ timeout: 30_000 });
}

test("Turn off writes the global list, moves the row to Off, and a reload keeps it off", async ({ page }) => {
  test.setTimeout(40_000);
  await openHosts(page);
  const row = github(page);
  await expect(row).toContainText("Signed in");
  await expect(row.getByRole("button", { name: "More for GitHub" })).toBeVisible();

  const recorded = record(page);
  const answered = page.waitForResponse((response) => isWrite(response.request()) && response.status() === 200);
  await row.getByRole("button", { name: "More for GitHub" }).click();
  // The on row's menu offers both actions: Turn off (the toggle) and Rescan (the whole scan).
  await expect(page.getByRole("menuitem", { name: "Turn off" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Rescan" })).toBeVisible();
  await page.getByRole("menuitem", { name: "Turn off" }).click();
  expect((await answered).status()).toBe(200);

  // No confirm and no toast: the row itself is the feedback.
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator(".toast")).toHaveCount(0);
  await expect(row.getByText("Off", { exact: true })).toBeVisible();
  await expect(row.getByRole("button", { name: "Turn on" })).toBeVisible();
  await expect(row.getByRole("button", { name: "More for GitHub" })).toHaveCount(0);
  await expect(row).not.toContainText("Signed in");
  // The quiet Off row's own styling marker.
  await expect(row).toHaveAttribute("data-off");
  recorded.stop();
  expect(recorded.writes).toHaveLength(1);
  const write = recorded.writes[0] as PreferenceWrite;
  expect(write.scope).toEqual({});
  expect(write.membership_version).toEqual(expect.any(String));
  expect(write.membership_version.length).toBeGreaterThan(0);
  expect(write.if_match[HOSTS_KEY]).toEqual(expect.any(String));
  expect((write.if_match[HOSTS_KEY] as string).length).toBeGreaterThan(0);
  expect(write.edits).toEqual({ [HOSTS_KEY]: { op: "set", value: ["github"] } });

  // The service's own reads say the same: the stored preference and the host's enabled flag.
  const preferences = await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences");
  expect(preferences.find((entry) => entry.key === HOSTS_KEY)?.value).toEqual(["github"]);
  const forges = await service.api<ForgeStatus[]>("GET", "/api/forges");
  expect(forges.find((forge) => forge.id === "github")).toMatchObject({ installed: true, signed_in: true, enabled: false });

  // A fresh page reads the stored preference and the scan's own enabled flag: still Off.
  await page.reload();
  await expect(github(page).getByText("Off", { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(github(page).getByRole("button", { name: "Turn on" })).toBeVisible();
  await expect(github(page).getByRole("button", { name: "More for GitHub" })).toHaveCount(0);
});

test("Turn on removes the host with one write and brings the Signed in row back, and a reload keeps it", async ({ page }) => {
  test.setTimeout(40_000);
  await openHosts(page);
  await expect(github(page).getByText("Off", { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(github(page).getByRole("button", { name: "Turn on" })).toBeVisible();

  const recorded = record(page);
  const answered = page.waitForResponse((response) => isWrite(response.request()) && response.status() === 200);
  await github(page).getByRole("button", { name: "Turn on" }).click();
  expect((await answered).status()).toBe(200);

  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator(".toast")).toHaveCount(0);
  // The row returns to Signed in once the scan that the write asked for reports the host enabled again.
  await expect(github(page)).toContainText("Signed in", { timeout: 30_000 });
  await expect(github(page).getByRole("button", { name: "More for GitHub" })).toBeVisible();
  await expect(github(page).getByRole("button", { name: "Turn on" })).toHaveCount(0);
  await expect(github(page)).not.toHaveAttribute("data-off");
  recorded.stop();
  expect(recorded.writes).toHaveLength(1);
  const write = recorded.writes[0] as PreferenceWrite;
  expect(write.scope).toEqual({});
  expect(write.membership_version).toEqual(expect.any(String));
  expect(write.membership_version.length).toBeGreaterThan(0);
  expect(write.if_match[HOSTS_KEY]).toEqual(expect.any(String));
  expect((write.if_match[HOSTS_KEY] as string).length).toBeGreaterThan(0);
  expect(write.edits).toEqual({ [HOSTS_KEY]: { op: "set", value: [] } });

  // The service's own reads: the list no longer holds GitHub and the scan reports it enabled.
  const preferences = await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences");
  expect(preferences.find((entry) => entry.key === HOSTS_KEY)?.value).toEqual([]);
  const forges = await service.api<ForgeStatus[]>("GET", "/api/forges");
  expect(forges.find((forge) => forge.id === "github")).toMatchObject({ installed: true, signed_in: true, enabled: true });

  await page.reload();
  await expect(github(page)).toContainText("Signed in", { timeout: 30_000 });
  await expect(github(page).getByRole("button", { name: "More for GitHub" })).toBeVisible();
});

test("the More menu's Rescan sends one whole-scan read and no preference write, and leaves the rows unchanged", async ({ page }) => {
  test.setTimeout(40_000);
  await openHosts(page);
  const row = github(page);
  await expect(row).toContainText("Signed in", { timeout: 30_000 });
  const before = await hosts(page).getByRole("row").allInnerTexts();
  expect(before.length).toBeGreaterThan(0);

  // Recorded only now: the section's own mount read has already finished and must not be counted as this Rescan.
  const recorded = record(page);
  const answered = page.waitForResponse((response) => isRescan(response.request()) && response.status() === 200);
  await row.getByRole("button", { name: "More for GitHub" }).click();
  await expect(page.getByRole("menuitem", { name: "Rescan" })).toBeVisible();
  await page.getByRole("menuitem", { name: "Rescan" }).click();
  const response = await answered;
  expect(response.status()).toBe(200);
  // The real scan answer still holds the host, signed in and enabled.
  const answer = (await response.json()) as ForgeStatus[];
  expect(answer.find((forge) => forge.id === "github")).toMatchObject({ installed: true, signed_in: true, enabled: true });
  // The row list re-renders from the new scan but does not change: same rows, same text, no Off row.
  await expect.poll(async () => hosts(page).getByRole("row").allInnerTexts()).toEqual(before);
  await expect(row.getByRole("button", { name: "More for GitHub" })).toBeVisible();
  await expect(hosts(page).getByRole("button", { name: "Turn on" })).toHaveCount(0);
  recorded.stop();
  expect(recorded.rescans).toHaveLength(1);
  expect(recorded.writes).toHaveLength(0);
});
