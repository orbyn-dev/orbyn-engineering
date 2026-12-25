import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { libraryReady, startService, type Service } from "./service";

/**
 * Real background git-fetch loop on trusted vs untrusted repos (K26).
 * Activity profile persistence, /api/shell reporting, and reset live in background-intervals.spec.ts.
 */

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, stdio: "ignore" });
const revParse = (cwd: string, ref: string) =>
  execFileSync("git", ["rev-parse", ref], { cwd, encoding: "utf8" }).trim();

async function openGeneral(page: Page, service: Service) {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${service.page}#/settings/general`);
  await expect(page.getByRole("radiogroup", { name: "Activity profile", exact: true })).toBeVisible({ timeout: 30_000 });
}

test("a 1-minute interval fetches origin for a trusted checkout while an untrusted checkout does not move", async ({ page }) => {
  // background.rs checks for preference changes every MAX_SLEEP (30 s), then waits the full
  // 60 s minimum period before fetching (up to ~90 s total from changing 5 -> 1).
  test.setTimeout(150_000);
  const workDir = mkdtempSync(join(tmpdir(), "orbyn-k26-git-"));
  const service = await startService({ parentStdin: true });

  try {
    await libraryReady(service);

    const bare = join(workDir, "origin.git");
    execFileSync("git", ["init", "--bare", "-q", "-b", "main", bare], { stdio: "ignore" });

    const publisher = join(workDir, "publisher");
    execFileSync("git", ["clone", "-q", bare, publisher], { stdio: "ignore" });
    writeFileSync(join(publisher, "one.txt"), "one\n");
    git(publisher, "add", "one.txt");
    git(publisher, "-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "one");
    git(publisher, "branch", "-M", "main");
    git(publisher, "push", "-q", "-u", "origin", "main");

    const trustedRepo = join(workDir, "trusted");
    const untrustedRepo = join(workDir, "untrusted");
    execFileSync("git", ["clone", "-q", bare, trustedRepo], { stdio: "ignore" });
    execFileSync("git", ["clone", "-q", bare, untrustedRepo], { stdio: "ignore" });

    const initialRev = revParse(trustedRepo, "origin/main");
    expect(revParse(untrustedRepo, "origin/main")).toBe(initialRev);

    writeFileSync(join(publisher, "two.txt"), "two\n");
    git(publisher, "add", "two.txt");
    git(publisher, "-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "two");
    git(publisher, "push", "-q", "origin", "main");
    const pushedRev = revParse(publisher, "HEAD");
    expect(pushedRev).not.toBe(initialRev);

    const trustedProject = await service.api<{ id: string }>("POST", "/api/projects/add", { path: trustedRepo });
    await service.api("POST", `/api/projects/${trustedProject.id}/trust`);
    await service.api<{ id: string }>("POST", "/api/projects/add", { path: untrustedRepo });

    await openGeneral(page, service);
    await page.getByRole("radiogroup", { name: "Activity profile", exact: true }).getByRole("radio", { name: "Performance", exact: true }).click();
    await service.api("PUT", "/api/preferences", { values: { automatic_git_fetch_minutes: 1 } });

    await expect
      .poll(async () => {
        const prefs = await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences");
        return [
          prefs.find((row) => row.key === "background_activity_profile")?.value,
          prefs.find((row) => row.key === "automatic_git_fetch_minutes")?.value,
        ];
      })
      .toEqual(["performance", 1]);

    await expect
      .poll(() => revParse(trustedRepo, "origin/main"), { timeout: 115_000, intervals: [1_000] })
      .toBe(pushedRev);
    expect(revParse(untrustedRepo, "origin/main")).toBe(initialRev);
  } finally {
    await service.stop();
    rmSync(workDir, { recursive: true, force: true });
  }
});
