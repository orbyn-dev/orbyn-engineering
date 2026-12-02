import { chmodSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { FAKE_ENGINE, startProject, type Service } from "./service";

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
 * prints them, and the engine then reports the new version from the service. Not covered: a failing installer, a refused update with an active
 * run, Codex and the other installers, and the installer's real output.
 *
 * POSIX only: the stand-ins are shell scripts.
 */

test.skip(process.platform === "win32", "The stand-in claude and npm are POSIX shell scripts.");
test.setTimeout(90_000);

const FROM = "2.1.150";
const TO = "2.1.151";
const LINES = ["fetching claude-code stand-in", "unpacking claude-code stand-in", "added 1 package"];

let root = "";
let service: Service;

test.beforeAll(async () => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "orbyn-engine-update-")));
  const modules = join(root, "lib", "node_modules");
  const bin = join(modules, "@anthropic-ai", "claude-code", "bin");
  mkdirSync(bin, { recursive: true });
  const stand = join(root, "bin");
  mkdirSync(stand, { recursive: true });
  const version = join(root, "version");
  writeFileSync(version, `${FROM}\n`);
  const claude = join(bin, "claude");
  // Only `--version` is answered here; the fake engine speaks the rest of the protocol.
  writeFileSync(claude, `#!/bin/sh\nif [ "$1" = "--version" ]; then printf '%s (Claude Code)\\n' "$(cat '${version}')"; exit 0; fi\nexec '${FAKE_ENGINE}' "$@"\n`);
  chmodSync(claude, 0o755);
  const npm = join(stand, "npm");
  writeFileSync(
    npm,
    `#!/bin/sh
case "$1" in
  root) printf '%s\\n' '${modules}' ;;
  install)
${LINES.map((line) => `    printf '%s\\n' '${line}'; sleep 1`).join("\n")}
    printf '%s\\n' '${TO}' > '${version}'
    ;;
esac
exit 0
`,
  );
  chmodSync(npm, 0o755);
  const started = await startProject({ path: [stand], env: { ORBYN_CLAUDE_BIN: claude }, fakeEngines: true });
  service = started.service;
});

test.afterAll(async () => {
  await service?.stop();
  if (root) rmSync(root, { recursive: true, force: true });
});

const claudeStatus = async () => (await service.api<{ id: string; version: string | null; update_command: string | null }[]>("GET", "/api/engines")).find((engine) => engine.id === "claude");

test("Update runs the owning installer, the dialog shows its lines as they print, and the engine reports the new version", async ({ page }) => {
  await expect.poll(async () => (await claudeStatus())?.version, { timeout: 30_000 }).toBe(FROM);
  expect((await claudeStatus())?.update_command).toContain("@anthropic-ai/claude-code");
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${service.page}#/settings/providers`);
  // The version column reads the CLI row; its details hold Update.
  await page.getByRole("button", { name: /Claude \(CLI\)/ }).first().click();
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
