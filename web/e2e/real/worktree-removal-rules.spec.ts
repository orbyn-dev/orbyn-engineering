import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { existsSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { startProject, type Service } from "./service";

/**
 * F30 / R5: a thread's worktree is a real `git worktree`, and the cleanup removes it only by its rules, against a real `orbynd`
 * and real Git: a thread settled less than the policy's age ago keeps it, an unsettled thread keeps it, a worktree with
 * uncommitted work keeps it (Git refuses and the preview says so), one deleted from disk is skipped without an error, and a
 * settled, clean worktree past the age is removed through `git worktree remove` and listed as removed in the report.
 */

let service: Service;
let projectId = "";
interface Thread { id: string; cwd: string; worktree: { path: string; branch?: string } | null }
interface Entry { kind: string; path: string; removed: boolean; eligible: boolean; reason: string }
interface Report { entries: Entry[] }

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" });
const policy = (days: number) => service.api("PUT", `/api/projects/${projectId}/preferences`, { values: { worktree_cleanup: { mode: "custom", rules: { settled_after_days: days } } } });
const worktrees = () => git(service.repo, "worktree", "list", "--porcelain");
async function tree(name: string, settled: boolean) {
  const made = await service.api<Thread>("POST", "/api/threads", { project_id: projectId, engine: "codex", worktree: name });
  if (settled) await service.api("PATCH", `/api/threads/${made.id}`, { settled: true });
  return made;
}
const preview = async (path: string) => (await service.api<{ entries: Entry[] }>("GET", "/api/storage/cleanup/preview")).entries.find((entry) => entry.path === path);
const clean = () => service.api<Report>("POST", "/api/storage/cleanup", {});

test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true })); });
test.afterAll(() => service.stop());

test("a thread's worktree is a real git worktree and the cleanup removes it only by its rules", async () => {
  test.setTimeout(120_000);

  // createWorktree: the thread's folder is a linked worktree of the project, on a branch of its own.
  const fresh = await tree("rule-fresh", true);
  expect(fresh.worktree?.path).toBeTruthy();
  const path = fresh.worktree!.path;
  expect(existsSync(join(path, ".git"))).toBe(true);
  expect(worktrees()).toContain(`worktree ${path}`);
  expect(git(path, "rev-parse", "--abbrev-ref", "HEAD").trim()).not.toBe("main");

  // Settled less than a day ago against a one-day rule: kept, and not offered.
  await policy(1);
  expect(await preview(path)).toBeUndefined();
  await clean();
  expect(existsSync(path)).toBe(true);

  // An unsettled thread keeps its worktree even when the rule is zero days.
  const live = await tree("rule-live", false);
  await policy(0);
  expect(await preview(live.worktree!.path)).toBeUndefined();

  // Uncommitted work is held: the preview names it, and a run leaves the folder.
  writeFileSync(join(path, "unsaved.txt"), "not committed\n");
  const held = await preview(path);
  expect(held).toMatchObject({ kind: "worktree", eligible: false });
  expect(held!.reason).toContain("uncommitted");
  await clean();
  expect(existsSync(path)).toBe(true);
  rmSync(join(path, "unsaved.txt"));

  // A worktree deleted from disk is skipped without an error; the same run removes the settled, clean one past the age
  // through Git and reports it as removed, and the unsettled thread's stays.
  const gone = await tree("rule-gone", true);
  rmSync(gone.worktree!.path, { recursive: true, force: true });
  const run = await clean();
  expect(run.entries.some((entry) => entry.path === gone.worktree!.path)).toBe(false);
  expect(run.entries.find((entry) => entry.path === path)).toMatchObject({ kind: "worktree", removed: true });
  expect(existsSync(path)).toBe(false);
  expect(worktrees()).not.toContain(`worktree ${path}`);
  expect(existsSync(live.worktree!.path)).toBe(true);
});
