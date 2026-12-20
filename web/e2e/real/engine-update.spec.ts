import { expect, test } from "@playwright/test";
import { FROM, LINES, startUpdateFixture, TO, type UpdateFixture } from "./engine-update-fixture";

/**
 * Updating an engine from the providers page, against a real `orbynd`: the service runs the installer that owns the binary and the page
 * follows its progress on the window's shared stream (topic `engine-updates`). The engine is a stand-in `claude` script inside a fake
 * global `node_modules/@anthropic-ai/claude-code/` that answers `--version` from a file and hands everything else to the fake engine binary;
 * the installer is a stand-in `npm` on the service PATH that prints three lines a second apart, then writes the new version.
 *
 * Real: the service's installer detection from the binary's path, `POST /api/engines/claude/update`, the installer process and its line
 * reader, the version probe after it, the stream topic and the confirm dialog's progress line. Stand-in: `npm` (no package is fetched) and
 * the `claude` binary (the fake engine behind a version file); no network and no real Claude Code.
 *
 * Covered: Update opens the confirm dialog naming the command, confirming sends one update, the installer's lines show in the dialog as it
 * prints them, and the engine then reports the new version from the service. Not covered here (a failing installer and a refused update are in engine-update-refusals.spec.ts): Codex and the other installers, and the installer's real output.
 *
 * POSIX only: the stand-ins are shell scripts.
 */

test.skip(process.platform === "win32", "The stand-in claude and npm are POSIX shell scripts.");
test.setTimeout(90_000);

let fixture: UpdateFixture;
test.beforeAll(async () => {
  fixture = await startUpdateFixture();
});
test.afterAll(() => fixture?.stop());

const service = () => fixture.service;
const claudeStatus = () => fixture.status();

test("Update runs the owning installer, the dialog shows its lines as they print, and the engine reports the new version", async ({ page }) => {
  await expect.poll(async () => (await claudeStatus())?.version, { timeout: 30_000 }).toBe(FROM);
  expect((await claudeStatus())?.update_command).toContain("@anthropic-ai/claude-code");
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${service().page}#/settings/providers`);
  // The shared Claude row opens engine details for both runtime paths.
  await page.getByRole("table", { name: "Providers" }).getByRole("button", { name: "Open Claude Code", exact: true }).click();
  await page.getByRole("button", { name: "Update", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Update Claude Code?" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("Orbyn runs the installer that owns this binary:");

  const updates: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === "/api/engines/claude/update") updates.push(request.url());
  });
  const answered = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/engines/claude/update");
  await dialog.getByRole("button", { name: "Update", exact: true }).click();
  // The installer prints a line a second; the first lines are on screen while it is still running.
  await expect(dialog.getByRole("status").filter({ hasText: LINES[0]! })).toBeVisible({ timeout: 20_000 });
  expect(updates).toHaveLength(1);
  const response = await answered;
  expect(response.status()).toBe(200);
  expect(await response.json()).toMatchObject({ id: "claude", version: TO });
  await expect.poll(async () => (await claudeStatus())?.version, { timeout: 20_000 }).toBe(TO);
  expect(updates).toHaveLength(1);
});
