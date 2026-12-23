import { expect, test, type Page } from "@playwright/test";
import { execFileSync, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import type { AccountView } from "../../src/generated/AccountView";
import { startService, type Service } from "./service";

const REQUIRE_ENGINE =
  process.env.ORBYN_E2E_REQUIRE_ENGINE === "1" || Boolean(process.env.ORBYN_E2E_ENGINE_URL?.trim());
const DEFAULT_ENGINE_URL = "http://127.0.0.1:8080";
const INVITE_PATTERN = /^[0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4}$/;
const EMAIL_CODE_PATTERN = /^[0-9A-Z]{4}-[0-9A-Z]{4}$/;
const PATIENCE_MS = 60_000;

test.skip(
  !REQUIRE_ENGINE,
  "Set ORBYN_E2E_REQUIRE_ENGINE=1 or ORBYN_E2E_ENGINE_URL to run live local-engine account E2E.",
);

function findEngineRepo(): string {
  const explicit = process.env.ORBYN_E2E_ENGINE_REPO?.trim();
  if (explicit) {
    if (!existsSync(join(explicit, "scripts/local.sh"))) {
      throw new Error("ORBYN_E2E_ENGINE_REPO does not contain scripts/local.sh");
    }
    return explicit;
  }
  let current = import.meta.dirname;
  for (let i = 0; i < 8; i++) {
    for (const candidate of [join(current, "orbyn-engine"), join(current, "repo", "orbyn-engine")]) {
      if (existsSync(join(candidate, "scripts/local.sh"))) return candidate;
    }
    const parent = dirname(current);
    if (parent === current) break;
    current = parent;
  }
  throw new Error("Could not locate orbyn-engine checkout; set ORBYN_E2E_ENGINE_REPO");
}

function mintInviteCode(engineRepo: string): string {
  const raw = execFileSync("bash", ["scripts/local.sh", "invite-code", "local-staging-e2e"], {
    cwd: engineRepo,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
  if (!INVITE_PATTERN.test(raw)) {
    throw new Error("scripts/local.sh invite-code did not return a valid invite code");
  }
  return raw;
}

async function pollLatestEmailCode(engineRepo: string, email: string): Promise<string> {
  const deadline = Date.now() + PATIENCE_MS;
  while (Date.now() < deadline) {
    const result = spawnSync("bash", ["scripts/local.sh", "latest-code", email], {
      cwd: engineRepo,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    if (result.error) throw result.error;
    const raw = (result.stdout ?? "").trim();
    if (EMAIL_CODE_PATTERN.test(raw)) return raw;
    await new Promise((done) => setTimeout(done, 500));
  }
  throw new Error("Worker did not log an email verification code before timeout");
}

async function expectNoSecretsInDom(page: Page, secrets: string[]) {
  const text = await page.locator("body").innerText();
  for (const secret of secrets) {
    expect(text.includes(secret), "A secret leaked into the page text").toBe(false);
  }
}

async function approveDeviceFromTrusted(
  trustedPage: Page,
  joiningPage: Page,
  password: string,
  expectedSecrets: string[],
) {
  await trustedPage.goto(trustedPage.url().split("#")[0] + "#/settings/account");
  await trustedPage.getByRole("button", { name: "Manage devices" }).click();
  const reviewButton = trustedPage.getByRole("button", { name: "Review" }).first();
  await expect(reviewButton).toBeVisible({ timeout: 30_000 });
  await reviewButton.click();

  const reviewDialog = trustedPage.getByRole("dialog", { name: "New sign-in" });
  await expect(reviewDialog).toBeVisible();
  await reviewDialog.getByRole("button", { name: "Allow", exact: true }).click();

  const confirmDialog = trustedPage.getByRole("dialog", { name: "Confirm it’s you" });
  await expect(confirmDialog).toBeVisible();
  await confirmDialog.getByLabel("Password", { exact: true }).fill(password);
  await confirmDialog.getByRole("button", { name: "Confirm", exact: true }).click();

  const digitsDialog = trustedPage.getByRole("dialog", { name: "Type these digits on the new device" });
  await expect(digitsDialog).toBeVisible({ timeout: 30_000 });
  const digits = (await digitsDialog.locator(".ac-digits b").innerText()).replace(/\D/g, "");
  expect(digits.length, "Expected 6 approval digits").toBe(6);

  await expect(
    joiningPage.getByRole("heading", { name: "Type the digits from your other device" }),
  ).toBeVisible({ timeout: 30_000 });
  for (let i = 0; i < 6; i++) {
    await joiningPage.getByRole("textbox", { name: `Digit ${i + 1} of 6` }).fill(digits[i] ?? "");
  }
  await joiningPage.getByRole("button", { name: "Continue" }).click();
  await expectNoSecretsInDom(trustedPage, expectedSecrets);
  await expectNoSecretsInDom(joiningPage, expectedSecrets);
}

test("real browser sign-up, sign-in, device approval, sign-out and settings sync against live local Engine", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const engineUrl = process.env.ORBYN_E2E_ENGINE_URL?.trim() || DEFAULT_ENGINE_URL;
  const engineRepo = findEngineRepo();
  const health = await fetch(`${engineUrl.replace(/\/$/, "")}/health`);
  expect(health.ok, `Engine health check failed for ${engineUrl}`).toBe(true);

  const email = `e2e-${randomBytes(6).toString("hex")}@example.com`;
  const password = `${randomBytes(6).toString("hex")}-${randomBytes(6).toString("hex")}`;
  const wrongPassword = `wrong-${randomBytes(6).toString("hex")}`;
  const invite = mintInviteCode(engineRepo);
  const secrets = [password, wrongPassword, invite];

  let service1: Service | null = null;
  let service2: Service | null = null;
  let context1: Awaited<ReturnType<typeof browser.newContext>> | null = null;
  let context2: Awaited<ReturnType<typeof browser.newContext>> | null = null;

  try {
    service1 = await startService({ engineUrl });
    context1 = await browser.newContext({ viewport: { width: 1400, height: 900 } });
    const page1 = await context1.newPage();

    // 1. Full in-app SignUpCard flow + reload persistence.
    await page1.goto(`${service1.page}#/settings/account`);
    await page1.getByRole("button", { name: "Create account" }).click();

    await page1.getByLabel("Invite code").fill(invite);
    await page1.getByRole("button", { name: "Continue" }).click();

    await expect(page1.getByLabel("Email")).toBeVisible();
    await page1.getByLabel("Email").fill(email);
    await page1.getByRole("button", { name: "Continue" }).click();

    await expect(page1.getByLabel("Password", { exact: true })).toBeVisible();
    await page1.getByLabel("Password", { exact: true }).fill(password);
    await page1.getByLabel("Confirm password", { exact: true }).fill(password);
    await page1.getByRole("button", { name: "Continue" }).click();

    await expect(page1.getByLabel("8-character code")).toBeVisible({ timeout: 30_000 });
    const emailCode = await pollLatestEmailCode(engineRepo, email);
    secrets.push(emailCode);

    await page1.getByLabel("8-character code").fill(emailCode);
    await page1.getByRole("button", { name: "Verify" }).click();

    await expect(page1.getByRole("heading", { name: "Your account is ready" })).toBeVisible({
      timeout: 30_000,
    });
    await page1.getByRole("button", { name: "Continue" }).click();

    await expect(page1.getByText(/Signed in on this device/)).toBeVisible({ timeout: 30_000 });
    await expect(page1.getByText(email)).toBeVisible();
    await expectNoSecretsInDom(page1, secrets);

    await page1.reload();
    await expect(page1.getByText(/Signed in on this device/)).toBeVisible({ timeout: 30_000 });
    await expect(page1.getByText(email)).toBeVisible();

    // 2. Boot isolated orbynd #2, test wrong password refusal + valid OPAQUE sign-in, and approve from #1.
    service2 = await startService({ engineUrl });
    context2 = await browser.newContext({ viewport: { width: 1400, height: 900 } });
    const page2 = await context2.newPage();

    await page2.goto(`${service2.page}#/settings/account`);
    await page2.getByRole("button", { name: "Sign in", exact: true }).click();

    await page2.getByLabel("Email").fill(email);
    await page2.getByLabel("Password", { exact: true }).fill(wrongPassword);
    await page2.locator("form.ac-form").getByRole("button", { name: "Sign in", exact: true }).click();
    await expect(
      page2.getByText("That email and password don’t match. Check them and try again."),
    ).toBeVisible({ timeout: 30_000 });
    const pwVal2 = await page2.getByLabel("Password", { exact: true }).inputValue();
    expect(pwVal2 === "", "Password input was not cleared").toBe(true);
    await expectNoSecretsInDom(page2, secrets);

    await page2.getByLabel("Password", { exact: true }).fill(password);
    await page2.locator("form.ac-form").getByRole("button", { name: "Sign in", exact: true }).click();
    await expect(
      page2.getByRole("heading", { name: "Approve this sign-in on another device" }),
    ).toBeVisible({ timeout: 30_000 });

    await approveDeviceFromTrusted(page1, page2, password, secrets);

    await expect(page2.getByText(/Signed in on this device/)).toBeVisible({ timeout: 30_000 });
    await expect(page2.getByText(email)).toBeVisible();

    // Verify both devices appear on the Devices list.
    await page1.goto(`${service1.page}#/settings/account`);
    await expect(page1.getByRole("heading", { name: "Devices · 2" })).toBeVisible({ timeout: 30_000 });
    await expect(page1.locator(".ac-devs > li")).toHaveCount(2);

    await page2.goto(`${service2.page}#/settings/account`);
    await expect(page2.getByRole("heading", { name: "Devices · 2" })).toBeVisible({ timeout: 30_000 });
    await expect(page2.locator(".ac-devs > li")).toHaveCount(2);

    // 3. Update a synced setting on device #1 and verify it syncs onto device #2's UI and API.
    await page1.goto(`${service1.page}#/settings/source-control?tab=worktrees`);
    const prefix1 = page1.getByRole("textbox", { name: "Branch prefix", exact: true });
    await expect(prefix1).toBeVisible({ timeout: 30_000 });
    await prefix1.fill("sync-check");
    await prefix1.blur();
    await expect(prefix1).toHaveValue("sync-check");

    await service1!.api("POST", "/api/account/sync/now", {});
    await expect
      .poll(
        async () => {
          const view = await service1!.api<AccountView>("GET", "/api/account");
          return view.sync.kind === "online" && view.sync.waiting === 0;
        },
        { timeout: 30_000, intervals: [250] },
      )
      .toBe(true);

    await expect
      .poll(
        async () => {
          await service2!.api("POST", "/api/account/sync/now", {});
          const pref = await service2!.api<{ rows: Array<{ key: string; value: unknown }> }>(
            "POST",
            "/api/settings/preferences/query",
            { scope: {}, keys: ["branch_name_prefix"] },
          );
          return pref.rows.find((row) => row.key === "branch_name_prefix")?.value;
        },
        { timeout: 30_000, intervals: [1000] },
      )
      .toBe("sync-check");

    await page2.goto(`${service2.page}#/settings/source-control?tab=worktrees`);
    await expect(page2.getByRole("textbox", { name: "Branch prefix", exact: true })).toHaveValue("sync-check", {
      timeout: 30_000,
    });

    // 4. Sign out on device #1, verify wrong password refusal and valid OPAQUE sign-in (approved by trusted #2).
    await page1.goto(`${service1.page}#/settings/account`);
    await page1.getByRole("button", { name: "Sign out", exact: true }).click();
    const signOutDialog = page1.getByRole("dialog", { name: /Sign out/ });
    await expect(signOutDialog).toBeVisible();
    await signOutDialog.getByRole("button", { name: "Sign out", exact: true }).click();

    await expect(
      page1.getByText("Signed out. Your threads, projects and settings are still on this computer."),
    ).toBeVisible({ timeout: 30_000 });

    await page1.getByRole("button", { name: "Sign in", exact: true }).click();
    await page1.getByLabel("Email").fill(email);
    await page1.getByLabel("Password", { exact: true }).fill(wrongPassword);
    await page1.locator("form.ac-form").getByRole("button", { name: "Sign in", exact: true }).click();
    await expect(
      page1.getByText("That email and password don’t match. Check them and try again."),
    ).toBeVisible({ timeout: 30_000 });
    const pwVal1 = await page1.getByLabel("Password", { exact: true }).inputValue();
    expect(pwVal1 === "", "Password input was not cleared").toBe(true);
    await expectNoSecretsInDom(page1, secrets);

    await page1.getByLabel("Password", { exact: true }).fill(password);
    await page1.locator("form.ac-form").getByRole("button", { name: "Sign in", exact: true }).click();
    await expect(
      page1.getByRole("heading", { name: "Approve this sign-in on another device" }),
    ).toBeVisible({ timeout: 30_000 });

    await approveDeviceFromTrusted(page2, page1, password, secrets);
    await expect(page1.getByText(/Signed in on this device/)).toBeVisible({ timeout: 30_000 });
    await expect(page1.getByText(email)).toBeVisible();
    await expectNoSecretsInDom(page1, secrets);
  } finally {
    await Promise.allSettled([context1?.close(), context2?.close()]);
    await Promise.allSettled([service1?.stop(), service2?.stop()]);
  }
});
