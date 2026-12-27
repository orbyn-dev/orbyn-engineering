import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { projectSettingsUrl, startProject, type Service } from "./service";

let service: Service;
let projectId: string;
const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ fakeEngines: true, forge: [], env: { ORBYN_E2E_GH_ACCOUNT: "octo" } }));
});
test.afterAll(async () => { await service?.stop(); });

async function openGit(page: Page, threadId: string, branch: string) {
  await page.goto(`${service.page}#/threads/${threadId}`);
  const trigger = page.getByRole("button", { name: "Git", exact: true });
  // Loading the branch resizes the trigger and dismisses any menu opened too early.
  await expect(trigger).toHaveText(branch);
  await trigger.click();
}

// Every scenario owns a repository, project and thread. No branch, index or
// generated result is inherited from another test.
async function fixture(name: string, remote = false) {
  const cwd = join(service.repo, "..", name); mkdirSync(cwd);
  git(cwd, "init", "-q", "-b", "main");
  git(cwd, "config", "user.name", "Test"); git(cwd, "config", "user.email", "test@example.com");
  writeFileSync(join(cwd, "README.md"), "# Initial fixture\n");
  git(cwd, "add", "."); git(cwd, "commit", "-qm", "initial");
  let remotePath = "";
  if (remote) {
    remotePath = join(service.repo, "..", `github.com/o/${name}.git`);
    execFileSync("git", ["init", "-q", "--bare", "-b", "main", remotePath]);
    // Give the identity check a GitHub fetch URL, but prohibit HTTPS and push only to the local bare repo.
    git(cwd, "config", "protocol.https.allow", "never");
    git(cwd, "remote", "add", "origin", "https://github.com/o/r.git");
    git(cwd, "remote", "set-url", "--push", "origin", remotePath);
    git(cwd, "push", "-q", "origin", "main");
  }
  const project = await service.api<{ id: string }>("POST", "/api/projects/add", { path: cwd });
  await service.api("POST", `/api/projects/${project.id}/trust`);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: project.id, engine: "claude", model: "fake-small", title: name });
  return { cwd, thread, remotePath };
}

test("opening, typing and cancelling never admit generation or change Git", async ({ page }) => {
  const { cwd, thread } = await fixture("writing-cancel");
  writeFileSync(join(cwd, "writing.txt"), "An unsubmitted change\n"); const head = git(cwd, "rev-parse", "HEAD");
  await openGit(page, thread.id, "main");
  await page.getByRole("menuitem", { name: "Commit", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Commit", exact: true });
  await expect(dialog.getByText(/Leave blank to auto-generate/)).toBeVisible();
  await dialog.getByLabel("Commit message").fill("An unsubmitted draft");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(git(cwd, "rev-parse", "HEAD")).toBe(head); expect(git(cwd, "diff", "--cached", "--name-only")).toBe("");
  const audit = await service.api<{ action: string }[]>("GET", `/api/audit?thread_id=${thread.id}`);
  expect(audit.filter((row) => row.action === "engine.one_shot")).toHaveLength(0);
});

test("confirmed blank commit text uses the guarded provider and actual change", async ({ page }) => {
  const { cwd, thread } = await fixture("writing-commit"); writeFileSync(join(cwd, "writing.txt"), "A bounded change é\n");
  await openGit(page, thread.id, "main");
  await page.getByRole("menuitem", { name: "Commit", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Commit", exact: true });
  await expect(dialog.getByLabel("Commit message")).toHaveValue("");
  await dialog.getByRole("button", { name: "Commit", exact: true }).click();
  await expect(dialog.getByRole("img", { name: "Done" })).toBeVisible();
  expect(git(cwd, "log", "-1", "--format=%s")).toBe("feat(git): describe the change");
  expect(git(cwd, "status", "--porcelain")).toBe("");
  const audit = await service.api<{ action: string }[]>("GET", `/api/audit?thread_id=${thread.id}`);
  expect(audit.filter((row) => row.action === "engine.one_shot")).toHaveLength(1);
});

test("confirmed blank PR text describes the range and publishes only to explicit doubles", async ({ page }) => {
  const { cwd, thread, remotePath } = await fixture("writing-pull", true);
  git(cwd, "switch", "-qc", "feature"); writeFileSync(join(cwd, "writing.txt"), "A real range change\n");
  git(cwd, "add", "."); git(cwd, "commit", "-qm", "fix: actual code change"); const head = git(cwd, "rev-parse", "HEAD");
  await openGit(page, thread.id, "feature");
  await page.getByRole("menuitem", { name: "Create pull request", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Create pull request", exact: true });
  // Wait for the identity banner to settle before it can move the branch picker.
  await expect(dialog.getByText("Verified", { exact: true })).toBeVisible();
  await dialog.getByLabel("Base branch").click();
  await page.getByRole("option", { name: "main", exact: true }).click();
  await expect(dialog.getByLabel("Pull request title")).toHaveValue(""); await expect(dialog.getByLabel("Description")).toHaveValue("");
  await dialog.getByRole("button", { name: "Create pull request", exact: true }).click();
  await expect(dialog.getByRole("link")).toHaveAttribute("href", "https://github.com/o/r/pull/100");
  const created = service.ghCalls().find((call) => call[1] === "create");
  const body = "## Summary\n- Describe the actual diff\n\n## Testing\n- Not run" +
    "\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";
  expect(created).toEqual(expect.arrayContaining(["--title", "feat(git): describe the change", "--body", body, "--base", "main"]));
  expect(git(cwd, "rev-parse", "HEAD")).toBe(head); expect(git(remotePath, "rev-parse", "feature")).toBe(head);
});

test("writing settings save and inherit through the real service at narrow width", async ({ page }, testInfo) => {
  await page.goto(await projectSettingsUrl(service, projectId, "source-control"));
  const mode = page.getByRole("button", { name: "Source control writing style" });
  await expect(mode).toHaveText("Repository conventions");
  await mode.click();
  await page.getByRole("option", { name: "Custom instructions", exact: true }).click();
  const instructions = page.getByLabel("Custom source control writing instructions");
  await expect(instructions).toBeVisible();
  await instructions.fill("Keep summaries short and include issue IDs");
  const saved = page.waitForResponse((response) => response.request().method() === "PUT" && new URL(response.url()).pathname === "/api/settings/preferences");
  await instructions.press("Tab");
  expect((await saved).ok()).toBe(true);
  await page.reload();
  await expect(instructions).toHaveValue("Keep summaries short and include issue IDs");
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(mode).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await page.screenshot({ path: testInfo.outputPath("writing-settings.png"), fullPage: true });
  await page.getByRole("button", { name: "Use inherited value for Writing style" }).click();
  await expect(mode).toHaveText("Repository conventions");
  await expect(instructions).toHaveCount(0);
});
