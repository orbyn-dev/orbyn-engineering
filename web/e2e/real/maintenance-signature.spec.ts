import { expect, test, type Page } from "@playwright/test";
import { frameEvidence } from "./frame-evidence";
import { startProject, type Service } from "./service";

/**
 * Maintenance > App updates when the desktop shell reports a refused update, on a real `orbynd` started with `--parent-stdin`
 * (`parentStdin`), so the test writes the shell's own JSON lines to it. The service's real `/api/updates` routes and status are
 * read by the page; no browser route is mocked.
 *
 * Real: the service's update state machine, `GET /api/updates`, the Download update / Retry download button and the banner.
 * Stand-in: the desktop shell (this test writes its `app_update_available` and `app_update_failed` lines) and the signature check
 * itself, which runs in the shell (`version_binding` in app_update.rs) and is not run here; its three sentences are sent as the
 * shell sends them.
 *
 * Covered: each of the shell's three signature sentences shows under "Couldn’t download 99.0.0. Try again." and the button reads
 * "Retry download"; a message that is not one of the three stays out of the banner. Not covered: the real signature check, a real
 * download or install, the installing phase, and the packaged app.
 */

test.setTimeout(60_000);

const VERSION = "99.0.0";
const RELEASE = "r1";
const UNSIGNED = "The update is unsigned, so it cannot be installed.";
const NO_VERSION = "The update signature does not carry the version it was signed for.";
const OTHER_VERSION = `The update was signed for version 98.0.0, not the announced ${VERSION}.`;

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ fakeEngines: true, parentStdin: true }));
});
test.afterAll(() => service?.stop());

type AppStatus = { operation: number; update_error?: string | null; failed_phase?: string | null; phase: string; can_apply: boolean };
const app = async (): Promise<AppStatus> => (await service.api<{ app: AppStatus }>("GET", "/api/updates")).app;

/** Presses the download button, waits for the service to start operation N, then has the shell report that it failed with `message`. */
async function refuse(page: Page, button: string, message: string): Promise<void> {
  const before = (await app()).operation;
  await page.getByRole("button", { name: button, exact: true }).click();
  await expect.poll(async () => (await app()).operation).toBeGreaterThan(before);
  const status = await app();
  service.shell({ type: "app_update_failed", release_id: RELEASE, operation: status.operation, message, retained: false });
  await expect.poll(async () => (await app()).update_error).toBe(message);
}

test("the Maintenance banner names the shell's signature reason and keeps any other message out", async ({ page }) => {
  await page.setViewportSize({ width: 1300, height: 900 });
  await page.goto(`${service.page}#/settings/maintenance`);
  service.shell({ type: "app_update_available", release_id: RELEASE, version: VERSION, notes: "A new build." });
  await expect.poll(async () => (await app()).can_apply).toBe(true);

  const banner = page.getByText(`Couldn’t download ${VERSION}. Try again.`);
  await refuse(page, "Download update", UNSIGNED);
  await expect(banner).toBeVisible();
  await expect(page.getByText(UNSIGNED, { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Retry download", exact: true })).toBeVisible();
  await frameEvidence(page, "maintenance-signature-unsigned");

  await refuse(page, "Retry download", NO_VERSION);
  await expect(page.getByText(NO_VERSION, { exact: true })).toBeVisible();
  await expect(page.getByText(UNSIGNED, { exact: true })).toHaveCount(0);

  await refuse(page, "Retry download", OTHER_VERSION);
  await expect(page.getByText(OTHER_VERSION, { exact: true })).toBeVisible();
  await expect(page.getByText(NO_VERSION, { exact: true })).toHaveCount(0);
  await frameEvidence(page, "maintenance-signature-other-version");

  // Any other text the shell sends stays out of the page.
  const stray = "disk write failed at /secret/path";
  await refuse(page, "Retry download", stray);
  await expect(banner).toBeVisible();
  await expect(page.getByText(stray)).toHaveCount(0);
  await expect(page.getByText(OTHER_VERSION, { exact: true })).toHaveCount(0);
});
