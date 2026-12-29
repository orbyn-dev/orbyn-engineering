import { expect, type Page } from "@playwright/test";
import { chmodSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FAKE_ENGINE, startProject, type Service } from "./service";

/** The version the stand-in `claude` reports before an update, and the one the stand-in installer writes. 2.1.150 is inside the signed manifest's supported range. */
export const FROM = "2.1.150";
export const TO = "2.1.151";
export const LINES = ["fetching claude-code stand-in", "unpacking claude-code stand-in", "added 1 package"];

export interface UpdateFixture {
  service: Service;
  projectId: string;
  /** The service's own view of the Claude engine. */
  status(): Promise<{ id: string; version: string | null; update_command: string | null; updating?: boolean } | undefined>;
  stop(): Promise<void>;
}

/**
 * A real `orbynd` whose Claude engine is a stand-in `claude` script inside a fake global `node_modules/@anthropic-ai/claude-code/` (it answers
 * `--version` from a file and hands everything else to the fake engine) and an `npm` on the service PATH: `npm root -g` names that
 * `node_modules`, and `npm install` prints `LINES` a second apart, then either writes `TO` and exits 0 or, with `fail`, exits 1 before it writes.
 * Both scripts exist before the service starts, which reads the engine once. POSIX shell only.
 */
export async function startUpdateFixture(options: { fail?: boolean } = {}): Promise<UpdateFixture> {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "orbyn-engine-update-")));
  const modules = join(root, "lib", "node_modules");
  const bin = join(modules, "@anthropic-ai", "claude-code", "bin");
  mkdirSync(bin, { recursive: true });
  const stand = join(root, "bin");
  mkdirSync(stand, { recursive: true });
  const version = join(root, "version");
  writeFileSync(version, `${FROM}\n`);
  const claude = join(bin, "claude");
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
${options.fail ? "    printf '%s\\n' 'npm ERR! stand-in installer failed' >&2\n    exit 1" : `    printf '%s\\n' '${TO}' > '${version}'`}
    ;;
esac
exit 0
`,
  );
  chmodSync(npm, 0o755);
  const { service, projectId } = await startProject({ path: [stand], env: { ORBYN_CLAUDE_BIN: claude }, fakeEngines: true });
  return {
    service,
    projectId,
    status: async () => (await service.api<{ id: string; version: string | null; update_command: string | null; updating?: boolean }[]>("GET", "/api/engines")).find((engine) => engine.id === "claude"),
    stop: async () => {
      await service.stop();
      rmSync(root, { recursive: true, force: true });
    },
  };
}

export async function openUpdateDialog(page: Page, fixture: UpdateFixture) {
  await expect.poll(async () => (await fixture.status())?.version, { timeout: 30_000 }).toBe(FROM);
  expect((await fixture.status())?.update_command).toContain("@anthropic-ai/claude-code");
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${fixture.service.page}#/settings/providers`);
  await page.getByRole("table", { name: "Providers" }).getByRole("button", { name: "Open Claude Code", exact: true }).click();
  await page.getByRole("tablist", { name: "Provider settings" }).getByRole("tab", { name: "Advanced", exact: true }).click();
  const advanced = page.getByRole("tabpanel", { name: "Advanced", exact: true });
  await advanced.getByRole("button", { name: "Update", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Update Claude Code?" });
  await expect(dialog).toBeVisible();
  return dialog;
}
