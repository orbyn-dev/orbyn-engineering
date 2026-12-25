import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import type { TaskFolder } from "../../../src/generated/TaskFolder";
import { send, settled, startProject } from "../service";

test("a Chat file mention opens the task worktree of its repository in Code", async ({ page }) => {
  test.setTimeout(60_000);
  const { service, projectId } = await startProject({ multiRepo: true, fakeEngines: true });
  try {
    const second = join(dirname(service.dataDir), "client");
    mkdirSync(second);
    writeFileSync(join(second, "notes.txt"), "secondary main checkout\n");
    for (const args of [["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "Notes"]]) {
      execFileSync("git", args, { cwd: second, stdio: "ignore" });
    }
    const repo = await service.api<{ id: string }>("POST", `/api/projects/${projectId}/repos/add-folder`, { path: second });
    await service.api("POST", `/api/projects/${projectId}/repos/${repo.id}/trust`);
    const thread = await service.api<{ id: string }>("POST", `/api/projects/${projectId}/repo-threads`, {
      repos: [projectId, repo.id].map(repo_id => ({ repo_id, base_branch: "main" })),
      engine: "codex", model: null, permission_mode: "supervised",
    });
    const folder = await service.api<TaskFolder>("GET", `/api/threads/${thread.id}/task-folder`);
    const pathFor = (id: string) => join(folder.root, folder.repos.find(item => item.repo_id === id)!.name, "notes.txt");
    writeFileSync(pathFor(projectId), "primary task checkout\n");
    writeFileSync(pathFor(repo.id), "secondary task checkout\n");
    const mention = folder.repos.find(item => item.repo_id === repo.id)!.name + "/notes.txt";
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${service.page}#/threads/${thread.id}`);
    await expect(page.getByRole("tab", { name: "Solo", exact: true })).toHaveCount(0);
    await page.getByRole("button", { name: "Composer actions" }).click();
    await expect(page.locator("form.composer").getByRole("img", { name: "Chief of Staff" })).toBeVisible();
    await page.keyboard.press("Escape");
    await send(page, `Read @${mention} for me`);
    await settled(service, thread.id);
    await page.getByRole("list", { name: "Sent with this message" })
      .getByRole("button", { name: `Show ${mention}`, exact: true }).click();
    const code = page.getByRole("region", { name: "Code workspace" });
    await expect(code.getByRole("tab", { name: "notes.txt" })).toHaveAttribute("aria-selected", "true");
    await expect(code.getByRole("textbox", { name: "notes.txt" })).toContainText("secondary task checkout");
  } finally {
    await service.stop();
  }
});
