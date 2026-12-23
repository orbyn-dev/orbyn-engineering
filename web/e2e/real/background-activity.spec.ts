import { expect, test, type Page, type Route } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { libraryReady, startService, type Service } from "./service";
import type { ShellStatus } from "../../src/generated/ShellStatus";

/**
 * Settings › General background activity profile, reset, and the real background
 * git-fetch loop on trusted vs untrusted repos (K26).
 */

const PROFILE_HINT = "Balances refresh speed and battery use.";

type CapturedWrite = Record<string, { op: string; value?: unknown }>;

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, stdio: "ignore" });
const revParse = (cwd: string, ref: string) =>
  execFileSync("git", ["rev-parse", ref], { cwd, encoding: "utf8" }).trim();

async function openGeneral(page: Page, service: Service) {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${service.page}#/settings/general`);
  await expect(page.getByRole("radiogroup", { name: "Activity profile", exact: true })).toBeVisible({ timeout: 30_000 });
}

test("Settings › General persists Activity profile, updates /api/shell profile, and resets to default", async ({ page }) => {
  test.setTimeout(60_000);
  const service = await startService({ parentStdin: true });
  const writes: CapturedWrite[] = [];
  const capturePreferenceWrites = async (route: Route) => {
    const request = route.request();
    if (request.method() === "PUT") {
      const body = request.postDataJSON() as { edits?: CapturedWrite } | null;
      if (body?.edits) writes.push(body.edits);
    }
    await route.continue();
  };

  try {
    await page.route("**/api/settings/preferences", capturePreferenceWrites);
    await openGeneral(page, service);

    const profileGroup = page.getByRole("radiogroup", { name: "Activity profile", exact: true });
    const balanced = profileGroup.getByRole("radio", { name: "Balanced", exact: true });
    const saver = profileGroup.getByRole("radio", { name: "Saver", exact: true });
    const performance = profileGroup.getByRole("radio", { name: "Performance", exact: true });

    await expect(balanced).toBeChecked();
    await expect(saver).toBeVisible();
    await expect(performance).toBeVisible();
    await expect(page.getByText(PROFILE_HINT, { exact: true })).toBeVisible();
    await expect(page.getByRole("spinbutton", { name: "Git fetch interval", exact: true })).toHaveCount(0);
    await expect(page.getByRole("spinbutton", { name: "Provider health interval", exact: true })).toHaveCount(0);

    const shellBackground = async () => (await service.api<ShellStatus>("GET", "/api/shell")).background;

    expect(await shellBackground()).toEqual({ paused: false, rule: null, profile: "balanced" });

    await saver.click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("saver");
    await expect(saver).toBeChecked();

    await performance.click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("performance");
    await expect(performance).toBeChecked();

    await balanced.click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("balanced");
    await expect(balanced).toBeChecked();

    // Switch back to Saver so reload persistence covers a non-default profile.
    await saver.click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("saver");
    await expect(saver).toBeChecked();

    await page.reload();
    await expect(saver).toBeChecked({ timeout: 30_000 });
    await expect(page.getByText(PROFILE_HINT, { exact: true })).toBeVisible();

    expect(writes).toContainEqual({ background_activity_profile: { op: "set", value: "saver" } });

    // Reset button returns Activity profile to its default.
    await page.getByRole("button", { name: "Reset Activity profile to default", exact: true }).click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("balanced");
    await expect(balanced).toBeChecked();
  } finally {
    await page.unroute("**/api/settings/preferences", capturePreferenceWrites);
    await service.stop();
  }
});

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
