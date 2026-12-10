import { expect, test, type Page, type Route } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { libraryReady, startService, type Service } from "./service";
import type { ShellStatus } from "../../src/generated/ShellStatus";

/**
 * Settings › General background activity profile, typed intervals, clamping,
 * reset, and the real background git-fetch loop on trusted vs untrusted repos (K26).
 */

const CADENCE_HINT = "Saver waits 3 times longer, Performance half as long, never under one minute.";
const PAUSE_RULES =
  "Pauses on screen lock, and on battery or Low Power Mode in Saver. Running threads continue.";

type CapturedWrite = Record<string, { op: string; value?: unknown }>;

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, stdio: "ignore" });
const revParse = (cwd: string, ref: string) =>
  execFileSync("git", ["rev-parse", ref], { cwd, encoding: "utf8" }).trim();

async function openGeneral(page: Page, service: Service) {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${service.page}#/settings/general`);
  await page.locator(".settings-main").getByRole("button", { name: /^Advanced/ }).click();
  await expect(page.getByRole("radiogroup", { name: "Activity profile", exact: true })).toBeVisible({ timeout: 30_000 });
}

test("Settings › General persists typed intervals, clamps 0 to 1, updates /api/shell profile, and resets to defaults", async ({ page }) => {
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
    const gitInterval = page.getByRole("spinbutton", { name: "Git fetch interval", exact: true });
    const healthInterval = page.getByRole("spinbutton", { name: "Provider health interval", exact: true });

    await expect(balanced).toBeChecked();
    await expect(saver).toBeVisible();
    await expect(performance).toBeVisible();
    await expect(gitInterval).toHaveValue("5");
    await expect(healthInterval).toHaveValue("5");
    await expect(page.getByText(CADENCE_HINT, { exact: true })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Pause background work", exact: true })).toBeVisible();
    await expect(page.getByText(PAUSE_RULES, { exact: true })).toBeVisible();
    await expect(page.getByText("Screen locked", { exact: true })).toBeVisible();

    const pref = async (key: string) =>
      (await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences")).find((row) => row.key === key)?.value;
    const shellBackground = async () => (await service.api<ShellStatus>("GET", "/api/shell")).background;

    expect(await shellBackground()).toEqual({ paused: false, rule: null, profile: "balanced" });

    // Type new intervals and verify PUT /api/settings/preferences writes them as typed.
    await gitInterval.fill("12");
    await gitInterval.press("Tab");
    await expect.poll(() => pref("automatic_git_fetch_minutes")).toBe(12);
    await expect(gitInterval).toBeEnabled();

    await healthInterval.fill("30");
    await healthInterval.press("Tab");
    await expect.poll(() => pref("provider_health_refresh_minutes")).toBe(30);
    await expect(healthInterval).toBeEnabled();

    expect(writes).toEqual([
      { automatic_git_fetch_minutes: { op: "set", value: 12 } },
      { provider_health_refresh_minutes: { op: "set", value: 30 } },
    ]);

    // Switching profile updates GET /api/shell background.profile while keeping stored intervals.
    await saver.click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("saver");
    await expect(saver).toBeChecked();
    await expect(gitInterval).toHaveValue("12");
    await expect(healthInterval).toHaveValue("30");

    await performance.click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("performance");
    await expect(performance).toBeChecked();

    await balanced.click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("balanced");
    await expect(balanced).toBeChecked();

    // Switch back to Saver so reload persistence covers a non-default profile as well as typed intervals.
    await saver.click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("saver");
    await expect(saver).toBeChecked();

    await page.reload();
    await page.locator(".settings-main").getByRole("button", { name: /^Advanced/ }).click();
    await expect(saver).toBeChecked({ timeout: 30_000 });
    await expect(gitInterval).toHaveValue("12");
    await expect(healthInterval).toHaveValue("30");
    await expect(page.getByText("On battery power", { exact: true })).toBeVisible();
    await expect(page.getByText("Low Power Mode", { exact: true })).toBeVisible();

    // Typing 0 clamps to 1 in the field before sending; 0 is never sent on the wire.
    await gitInterval.fill("0");
    await gitInterval.press("Tab");
    await expect(gitInterval).toHaveValue("1");
    await expect.poll(() => pref("automatic_git_fetch_minutes")).toBe(1);
    await expect(gitInterval).toBeEnabled();
    expect(writes.some((edit) => Object.values(edit).some((entry) => entry.value === 0))).toBe(false);
    expect(writes.at(-1)).toEqual({ automatic_git_fetch_minutes: { op: "set", value: 1 } });

    // Reset buttons return each customized preference to its default.
    await page.getByRole("button", { name: "Reset Activity profile to default", exact: true }).click();
    await expect.poll(async () => (await shellBackground()).profile).toBe("balanced");
    await expect(balanced).toBeChecked();

    await page.getByRole("button", { name: "Reset Git fetch interval to default", exact: true }).click();
    await expect.poll(() => pref("automatic_git_fetch_minutes")).toBe(5);
    await expect(gitInterval).toHaveValue("5");

    await page.getByRole("button", { name: "Reset Provider health interval to default", exact: true }).click();
    await expect.poll(() => pref("provider_health_refresh_minutes")).toBe(5);
    await expect(healthInterval).toHaveValue("5");
  } finally {
    await page.unroute("**/api/settings/preferences", capturePreferenceWrites);
    await service.stop();
  }
});

test("a 1-minute typed interval fetches origin for a trusted checkout while an untrusted checkout does not move", async ({ page }) => {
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
    const gitInterval = page.getByRole("spinbutton", { name: "Git fetch interval", exact: true });
    await expect(gitInterval).toBeEnabled();
    await gitInterval.fill("1");
    await gitInterval.press("Tab");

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
