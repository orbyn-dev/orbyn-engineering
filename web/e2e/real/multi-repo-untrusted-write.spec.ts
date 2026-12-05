import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * #1052: a hunk write refused with `409 repo_untrusted` shows the service's message and a "Trust repository…" button, and the trust
 * dialog it opens is one write. Through a real `orbynd` with ORBYN_MULTI_REPO=1: a thread in two repositories, the second one's
 * changed file open in Changes, then that repository goes untrusted behind the page (its row's `trusted` flag, which no route
 * clears) and the hunk revert is refused. The file is untouched. Trusting it clears the notice and repeats nothing; the person
 * reverts again and the write goes through.
 */

test.setTimeout(60_000);

const BASE = "# second base\n";
const CHANGED = "# second base\nsecond repository change\n";

let service: Service;
let projectId = "";
let secondRepoId = "";
let secondName = "";
let secondWorktree = "";
let threadId = "";

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, stdio: "ignore" });

function setTrusted(id: string, trusted: boolean) {
  const db = new DatabaseSync(join(service.dataDir, "orbyn.sqlite3"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    db.prepare("UPDATE project_repos SET trusted = ? WHERE id = ?").run(trusted ? 1 : 0, id);
  } finally {
    db.close();
  }
}

test.beforeAll(async () => {
  // builtUi: false: needs the dev-preview person key, which a production build lacks without a desktop shell (Trust and write actions stay hidden)
  ({ service, projectId } = await startProject({ multiRepo: true, fakeEngines: true, builtUi: false }));
  const path = join(dirname(service.dataDir), "second-repo");
  mkdirSync(path);
  writeFileSync(join(path, "notes.txt"), BASE);
  for (const args of [["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First"]]) git(path, ...args);
  const repo = await service.api<{ id: string }>("POST", `/api/projects/${projectId}/repos/add-folder`, { path });
  secondRepoId = repo.id;
  await service.api("POST", `/api/projects/${projectId}/repos/${secondRepoId}/trust`);
  const thread = await service.api<{ id: string }>("POST", `/api/projects/${projectId}/repo-threads`, {
    repos: [{ repo_id: projectId, base_branch: "main" }, { repo_id: secondRepoId, base_branch: "main" }],
    engine: "codex",
    model: null,
    permission_mode: "supervised",
  });
  threadId = thread.id;
  const folder = await service.api<{ root: string; repos: { repo_id: string; name: string }[] }>("GET", `/api/threads/${threadId}/task-folder`);
  secondName = folder.repos.find((entry) => entry.repo_id === secondRepoId)?.name ?? "";
  secondWorktree = join(folder.root, secondName);
  writeFileSync(join(secondWorktree, "notes.txt"), CHANGED);
});
test.afterAll(() => service.stop());

test("a hunk revert refused as repo_untrusted offers the trust dialog; trusting writes once and the revert then goes through", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  const panel = await openPanelTab(page, "Diff");
  const group = panel.getByRole("group", { name: "Changed files" }).getByRole("group", { name: `${secondName} changes` });
  await group.getByRole("button", { name: /^Modified notes\.txt/ }).click();
  const view = page.locator("[data-diff-file='notes.txt']");
  await expect(view.locator(".repo-pill")).toHaveText(secondName);
  await expect(view.getByText("second repository change")).toBeVisible();

  // The repository goes untrusted after the diff was read.
  setTrusted(secondRepoId, false);
  const revert = async () => {
    const button = view.getByRole("button", { name: "Revert hunk", exact: true }).first();
    await button.scrollIntoViewIfNeeded();
    await view.locator(".hh2").first().hover();
    await button.click();
    await page.getByRole("dialog", { name: "Revert this hunk?" }).getByRole("button", { name: "Revert hunk" }).click();
  };
  await revert();
  const alert = page.getByRole("alert").filter({ hasText: "Nothing was changed." });
  await expect(alert).toBeVisible();
  await expect(alert.getByRole("button", { name: "Trust repository…" })).toBeVisible();
  expect(readFileSync(join(secondWorktree, "notes.txt"), "utf8")).toBe(CHANGED);

  // Trusting is exactly one trust write, and it does not repeat the refused revert.
  const trustWrites: string[] = [];
  const writes: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && request.url().endsWith(`/repos/${secondRepoId}/trust`)) trustWrites.push(request.url());
    if (request.method() === "PUT" && request.url().includes("/files/content")) writes.push(request.url());
  });
  await alert.getByRole("button", { name: "Trust repository…" }).click();
  const dialog = page.getByRole("dialog", { name: `Trust ${secondName}?` });
  await dialog.getByRole("button", { name: "Trust folder" }).dblclick();
  await expect(page.getByRole("alert").filter({ hasText: "Nothing was changed." })).toHaveCount(0);
  expect(trustWrites).toHaveLength(1);
  expect(writes).toHaveLength(0);
  expect(readFileSync(join(secondWorktree, "notes.txt"), "utf8")).toBe(CHANGED);
  const rows = await service.api<{ repositories: { id: string; trusted: boolean }[] }>("GET", `/api/projects/${projectId}/repos`);
  expect(rows.repositories.find((row) => row.id === secondRepoId)?.trusted).toBe(true);

  // The person tries again: now the write is accepted and the file is back at its base.
  await expect(view.getByText("second repository change")).toBeVisible();
  await revert();
  await expect.poll(() => readFileSync(join(secondWorktree, "notes.txt"), "utf8")).toBe(BASE);
});
