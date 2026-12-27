import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { startProject, type Service } from "./service";

/**
 * pr-detail-none (issue 2751): a branch no thread works on shows the same counts, drafted title and actions as one a thread works on.
 * The branch is a real Git branch in the project's real repository with a real bare `origin`; the service reads its counts and title
 * from Git, Push really pushes to that remote, and Open a pull request reaches the stand-in `gh`. No thread is ever created.
 */
let service: Service;
let projectId = "";
const branch = "feat/real-none";

const git = (...args: string[]) =>
  execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.com", ...args], { cwd: service.repo, encoding: "utf8" }).trim();

test.beforeAll(async () => {
  // Set the account before any startup probe can cache the forge status.
  ({ service, projectId } = await startProject({ fakeEngines: true, forge: [], env: { ORBYN_E2E_GH_ACCOUNT: "octo" } }));
  // Forge identity reads the fetch URL. Keep pushes on the bare fixture and prohibit network fetches.
  git("config", "protocol.https.allow", "never");
  git("remote", "set-url", "--push", "origin", service.remote);
  git("remote", "set-url", "origin", "https://github.com/o/r.git");
  git("checkout", "-q", "-b", branch);
  writeFileSync(join(service.repo, "login.txt"), "one\ntwo\n");
  git("add", "login.txt");
  git("commit", "-qm", "Add the real login page");
  git("checkout", "-q", "main");
});
test.afterAll(async () => { await service?.stop(); });

test("a branch with no thread shows its counts and drafted title, pushes, and opens a pull request", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  expect(await service.api<unknown[]>("GET", "/api/threads")).toHaveLength(0);

  await page.goto(`${service.page}#/pulls/${projectId}/branch/${encodeURIComponent(branch)}`);
  const view = page.getByRole("article", { name: `Branch ${branch}` });
  await expect(view.getByText("1 file changed, +2 −0, not pushed.")).toBeVisible({ timeout: 30_000 });
  await expect(view.getByRole("textbox", { name: "Title" })).toHaveValue("Add the real login page");
  await expect(view.getByText(/No thread works on this branch/)).toHaveCount(0);

  // Push goes to the real remote.
  await view.getByRole("button", { name: "Push" }).click();
  await expect(view.getByText("1 file changed, +2 −0, pushed.")).toBeVisible({ timeout: 30_000 });
  await expect(view.getByRole("button", { name: "Push" })).toHaveCount(0);
  expect(execFileSync("git", ["ls-remote", "--heads", service.remote, branch], { encoding: "utf8" })).toContain(`refs/heads/${branch}`);

  // Open a pull request with an edited title: the forge is asked for this branch with that title, and its page opens in place.
  await view.getByRole("textbox", { name: "Title" }).fill("Add the login page");
  await view.getByRole("button", { name: "Open a pull request" }).click();
  await expect(page.getByRole("article", { name: "Add the login page" })).toBeVisible({ timeout: 30_000 });
  const create = service.ghCalls().find((call) => call[0] === "pr" && call[1] === "create");
  expect(create).toBeDefined();
  expect(create).toContain("Add the login page");
  expect(create).toContain(branch);
  expect(await service.api<unknown[]>("GET", "/api/threads")).toHaveLength(0);
});
