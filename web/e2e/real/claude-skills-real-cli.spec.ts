import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { startProject, type Service } from "./service";

/**
 * Skills from a plugin that Claude Code's own `claude plugin install` wrote, not one the spec laid out by hand, and the
 * installed `claude` program (logged out here: the service runs it with a throwaway HOME and CLAUDE_CONFIG_DIR) as the
 * engine instead of the protocol double. A real turn needs the person's own Claude sign-in and is not run.
 */

let service: Service;
let projectId = "";
let claudeProgram = true;

const box = (page: Page) => page.getByRole("textbox", { name: /^Message/ });

function claude(config: string, home: string, ...args: string[]): string {
  return execFileSync("claude", args, { env: { ...process.env, HOME: home, CLAUDE_CONFIG_DIR: config }, encoding: "utf8", timeout: 60_000 });
}

test.beforeAll(async () => {
  try {
    execFileSync("claude", ["--version"], { stdio: "ignore" });
  } catch {
    claudeProgram = false;
    return;
  }
  ({ service, projectId } = await startProject({ fakeEngines: false }));
  const root = dirname(service.dataDir);
  const config = join(root, "claude");
  const home = join(root, "claude-home");
  mkdirSync(config, { recursive: true });
  mkdirSync(home, { recursive: true });

  // A local marketplace holding one plugin with one skill.
  const marketplace = join(root, "marketplace");
  mkdirSync(join(marketplace, ".claude-plugin"), { recursive: true });
  mkdirSync(join(marketplace, "demo/.claude-plugin"), { recursive: true });
  mkdirSync(join(marketplace, "demo/skills/plugin-skill"), { recursive: true });
  writeFileSync(join(marketplace, ".claude-plugin/marketplace.json"), JSON.stringify({ name: "mkt", owner: { name: "local" }, plugins: [{ name: "demo", source: "./demo", description: "Local test plugin" }] }));
  writeFileSync(join(marketplace, "demo/.claude-plugin/plugin.json"), JSON.stringify({ name: "demo", version: "1.0.0", description: "Local test plugin" }));
  writeFileSync(join(marketplace, "demo/skills/plugin-skill/SKILL.md"), "---\nname: plugin-skill\ndescription: From a plugin\n---\nbody\n");
  claude(config, home, "plugin", "marketplace", "add", marketplace);
  claude(config, home, "plugin", "install", "demo@mkt");
});
test.afterAll(() => service?.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

test("the $ menu offers a skill from a plugin Claude Code itself installed", async ({ page }) => {
  test.skip(!claudeProgram, "The claude program is not installed here.");
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "claude",
    model: null,
    title: "Skills",
    worktree: null,
    skill_profile: null,
  });
  await page.goto(`${service.page}#/threads/${thread.id}`);

  await box(page).pressSequentially("$demo:plugin");
  await expect(page.getByRole("option", { name: "$demo:plugin-skill" })).toBeVisible();
  await box(page).press("Enter");
  await expect(box(page)).toHaveValue("$demo:plugin-skill ");
});
