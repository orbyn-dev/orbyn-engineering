import { expect, test } from "@playwright/test";
import { chmodSync, copyFileSync, existsSync, mkdtempSync, rmSync, readdirSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { startProject, type Service } from "./service";

/**
 * I53, provider discovery on the real service: the service looks for engines on its own PATH — one fake engine binary
 * named `cline` and one named `cursor-agent` (their executable names on Windows) are found and shown with their own
 * program path (ACP engines carry no version), and discovery installs nothing; an instance's configured `program` is the
 * program that is used; and nothing is written to the PATH folder by discovery.
 */

type Engine = { id: string; name: string; installed: boolean; path: string | null; version: string | null; instance_of?: string };

let service: Service;
let root = "";
let forgeBin = "";

const suffix = process.platform === "win32" ? ".exe" : "";
const executable = join(dirname(process.env.ORBYN_BIN ?? resolve(import.meta.dirname, "../../../target/debug/orbynd")), `orbyn-fake-engine${suffix}`);

/**
 * A PATH entry that runs the protocol double: a link where the OS allows one, and a copy on a stock Windows box, which
 * refuses a file symlink without Developer Mode (EPERM, or EACCES when a policy takes the right away). A copy runs the
 * same, so discovery reads the same on either machine.
 */
function linkEngine(name: string, folder = forgeBin): string {
  const target = join(folder, `${name}${suffix}`);
  if (!existsSync(target)) {
    try {
      symlinkSync(executable, target);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (process.platform !== "win32" || (code !== "EPERM" && code !== "EACCES")) throw error;
      copyFileSync(executable, target);
    }
  }
  chmodSync(target, 0o755);
  return target;
}

/**
 * The program path the service reports for a PATH entry. Windows resolves a bare engine name to its `.exe` and spells
 * the extension as PATHEXT does (`cline.EXE`), while a path it was given already carries the extension and reads back
 * as given; elsewhere the entry is reported as placed.
 */
function expectEnginePath(actual: string | null | undefined, entry: string) {
  if (process.platform === "win32") expect(actual?.toLowerCase()).toBe(entry.toLowerCase());
  else expect(actual).toBe(entry);
}

test.beforeAll(async () => {
  // A PATH folder of the service host holding two engine names, both links to the protocol double.
  root = mkdtempSync(join(tmpdir(), "orbyn-provider-discovery-"));
  forgeBin = mkdtempSync(join(root, "bin-"));
  for (const name of ["cline", "cursor-agent"]) linkEngine(name);
  ({ service } = await startProject({ discoverKnownEngines: true, path: [forgeBin], fakeEngines: false }));
});

test.afterAll(async () => {
  try {
    await service?.stop();
  } finally {
    if (root) rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});

test("a fake engine named on PATH and a cursor-agent binary are discovered with their own path", async () => {
  const engines = await service.api<Engine[]>("GET", "/api/engines");
  const cline = engines.find((engine) => engine.id === "cline");
  expect(cline).toMatchObject({ id: "cline", name: "Cline", installed: true });
  expectEnginePath(cline?.path, join(forgeBin, `cline${suffix}`));
  // The Cursor engine is reached through its `cursor-agent` program, and the PATH lookup found that name.
  const cursor = engines.find((engine) => engine.id === "cursor");
  expect(cursor).toMatchObject({ id: "cursor", name: "Grok Build (Cursor)", installed: true });
  expectEnginePath(cursor?.path, join(forgeBin, `cursor-agent${suffix}`));
  // ACP engines report no version: their probe is a path and auth state (the ACP driver's probe), not a version command.
  expect([cline?.version ?? null, cursor?.version ?? null]).toEqual([null, null]);

  // Discovery installs nothing: the PATH folder holds only the two entries the spec made.
  expect(readdirSync(forgeBin).sort()).toEqual([`cline${suffix}`, `cursor-agent${suffix}`]);
});

test("an instance's program override outside PATH is the program the service uses", async () => {
  // A folder that is not on the service's PATH: only the configured `program` can reach it, so this is the override alone.
  const off = mkdtempSync(join(root, "override-"));
  const away = linkEngine("away-agent", off);
  const lone = { id: "offpath", driver: "_local_acp", name: "Off PATH override", program: away, args: [], enabled: true };
  await service.api("PUT", "/api/preferences", { values: { provider_instances: [lone] } });
  const engines = await service.api<Engine[]>("GET", "/api/engines");
  expect(engines.find((engine) => engine.id === "offpath")).toMatchObject({ id: "offpath", name: "Off PATH override", installed: true, path: away, instance_of: "_local_acp" });
  // A program that does not exist is reported as not installed, never silently replaced by a PATH lookup.
  const missing = { ...lone, id: "nowhere", name: "Missing override", program: join(off, `no-such-agent${suffix}`) };
  await service.api("PUT", "/api/preferences", { values: { provider_instances: [lone, missing] } });
  const again = await service.api<Engine[]>("GET", "/api/engines");
  expect(again.find((engine) => engine.id === "nowhere")?.installed).toBe(false);
  await service.api("PUT", "/api/preferences", { values: { provider_instances: [] } });
});

test("an instance's program override is the program the service uses", async () => {
  const override = linkEngine("custom-agent");
  const instance = { id: "pathless", driver: "_local_acp", name: "Pathless override", program: override, args: [], enabled: true };
  await service.api("PUT", "/api/preferences", { values: { provider_instances: [instance] } });
  const engines = await service.api<Engine[]>("GET", "/api/engines");
  expect(engines.find((engine) => engine.id === "pathless")).toMatchObject({ id: "pathless", name: "Pathless override", installed: true, path: override, instance_of: "_local_acp" });
  // The override is the program the service uses for this instance; it is not a known engine name, and it lives in the same
  // PATH folder, so the assertion is about the configured program rather than about PATH discovery.
  expect(readdirSync(forgeBin).sort()).toEqual([`cline${suffix}`, `cursor-agent${suffix}`, `custom-agent${suffix}`]);
});

test("Settings › Providers lists the engines the service found on PATH as installed", async ({ page }) => {
  await page.goto(`${service.page}#/settings/providers`);
  const providers = page.getByRole("table", { name: "Other providers", exact: true });
  await expect(providers).toBeVisible();
  for (const name of ["Cline", "Grok Build (Cursor)"]) {
    const open = page.getByRole("button", { name: `Open ${name}`, exact: true });
    const row = providers.getByRole("row").filter({ has: open });
    await expect(row).toBeVisible();
    await expect(row).not.toContainText(/not installed/i);
    // A provider can be installed without being ready to run. Check the installation stage itself.
    await providers.locator(open).click();
    await page.getByText("Runtime diagnostics", { exact: true }).click();
    const steps = page.getByRole("list", { name: "Readiness steps" });
    const installed = steps.getByRole("listitem").filter({ has: page.getByText("Installed", { exact: true }) });
    await expect(installed).toContainText("Passed");
    await page.getByRole("button", { name: "All providers", exact: true }).click();
  }
});
