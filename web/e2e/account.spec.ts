import { expect, test, type Page } from "@playwright/test";

/** The account against the mock's throwaway stand-in; the default scenario has the sign-in gate off. */
const PASSWORD = "correct horse battery";

async function open(page: Page, scenario: string, hash = "#/settings") {
  await page.goto(`/__mock/scenario/${scenario}`);
  await page.goto(`/${hash}`);
}

test("with the gate off there is no Account in Settings and the footer is the plain Settings row", async ({ page }) => {
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const workspace = page.getByRole("navigation", { name: "Workspace", exact: true });
  const settings = workspace.getByRole("link", { name: "Settings", exact: true });
  await settings.click();
  const sections = page.getByRole("navigation", { name: "Settings sections" });
  await expect(sections.getByRole("link", { name: "General", exact: true })).toHaveAttribute("aria-current", "page");
  await expect(sections.getByRole("link", { name: "Account & Sync", exact: true })).toHaveCount(0);

  // The legacy Account address opens System even when its account block is gated off.
  await page.goto("/#/settings/account");
  await expect(sections.getByRole("link", { name: "System", exact: true })).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("heading", { name: "Storage & retention" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Account & sync", exact: true })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Sign in to sync settings" })).toHaveCount(0);

  await page.getByRole("button", { name: "Return to workspace", exact: true }).click();
  await expect(settings).toBeVisible();
  await expect(page.getByRole("button", { name: /Account and sync/ })).toHaveCount(0);
});

test("creates an account in five steps: invite, email, password, emailed code, done, then pauses and resumes sync", async ({ page }) => {
  await open(page, "account", "#/settings/account");
  await expect(page.getByRole("heading", { name: "Sign in to sync settings", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Create account" }).click();
  await page.getByLabel("Invite code").fill("k7qm 2xwh 9qxa 3c2d");
  await expect(page.getByLabel("Invite code")).toHaveValue("K7QM-2XWH-9QXA-3C2D");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Step 2 of 5 · Email")).toBeVisible();
  await expect(page.getByText("Invite accepted")).toBeVisible();
  await page.getByLabel("Email").fill("new@example.com");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Step 3 of 5 · Password")).toBeVisible();
  await page.getByLabel("Password", { exact: true }).fill("too short");
  await page.getByLabel("Confirm password").fill("too short");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Too short. Use at least 12 characters.")).toBeVisible();
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await page.getByLabel("Confirm password").fill("not the same phrase");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("The two passwords don’t match.")).toBeVisible();
  await page.getByLabel("Confirm password").fill(PASSWORD);
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Step 4 of 5 · Check your email")).toBeVisible();
  await page.getByLabel("8-character code").fill("abcdefgh");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByText("Step 5 of 5 · Done")).toBeVisible();
  await expect(page.getByText("Your account is ready")).toBeVisible();
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Signed in on this device · This computer")).toBeVisible();

  await page.getByRole("region", { name: "Settings", exact: true }).getByRole("button", { name: "Return to workspace", exact: true }).click();
  const line = page.getByRole("button", { name: "Account and sync: Synced" });
  await expect(line).toBeVisible();
  await line.click();
  const popover = page.getByRole("dialog", { name: "Sync" });
  await expect(popover).toContainText("Up to date");
  await popover.getByRole("button", { name: "Pause sync" }).click();
  await expect(page.getByRole("button", { name: "Account and sync: Paused" })).toBeVisible();
  await popover.getByRole("button", { name: "Resume sync" }).click();
  await expect(page.getByRole("button", { name: "Account and sync: Synced" })).toBeVisible();
});

test("signs in with a wrong password, then right, and with a two-factor code", async ({ page }) => {
  await open(page, "account", "#/settings/account");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByLabel("Email").fill("two@example.com");
  await page.getByLabel("Password").fill("nope");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByText("That email and password don’t match. Check them and try again.")).toBeVisible();
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByText("Enter your two-factor code")).toBeVisible();
  await page.getByLabel("6-digit code").fill("000000");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByText(/4 tries left/)).toBeVisible();
  await page.getByLabel("6-digit code").fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByText("Signed in on this device · This computer")).toBeVisible();
});

test("in a narrow window the sync status is one button in the title bar", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 820 });
  await open(page, "account", "#/settings/account");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByLabel("Email").fill("dev@example.com");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  const button = page.locator(".titlebar").getByRole("button", { name: "Sync: Synced" });
  await expect(button).toBeVisible();
  await button.click();
  await expect(page.getByRole("dialog", { name: "Sync" })).toContainText("Your settings are the same on every signed-in computer.");
});

test("removes a device with the password, then signs out and the page says what stayed", async ({ page }) => {
  await open(page, "account", "#/settings/account");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByLabel("Email").fill("dev@example.com");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByRole("button", { name: "Manage devices" }).click();
  await expect(page.getByRole("listitem", { name: "Mac mini" })).toBeVisible();
  await page.getByRole("listitem", { name: "Mac mini" }).getByRole("button", { name: /^Device menu/ }).click();
  await page.getByRole("menuitem", { name: "Remove" }).click();
  await page.getByRole("button", { name: "Remove device" }).click();
  const confirm = page.getByRole("dialog", { name: "Confirm it’s you" });
  await expect(confirm.getByText("To remove Mac mini")).toBeVisible();
  await confirm.getByLabel("Password").fill(PASSWORD);
  await confirm.getByRole("button", { name: "Confirm" }).click();
  await expect(page.getByText("Mac mini was removed.")).toBeVisible();
  await expect(page.getByRole("listitem", { name: "Mac mini" })).toHaveCount(0);
  await page.getByRole("button", { name: "Account", exact: true }).click();
  await page.getByRole("button", { name: "Sign out", exact: true }).click();
  await page.getByRole("dialog", { name: "Sign out of this computer?" }).getByRole("button", { name: "Sign out" }).click();
  await expect(page.getByText("Signed out. Your threads, projects and settings are still on this computer.")).toBeVisible();
});

test("signs out everywhere only after the password for that action", async ({ page }) => {
  await open(page, "account", "#/settings/account");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByLabel("Email").fill("dev@example.com");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByRole("button", { name: "Sign out everywhere…" }).click();
  await page.getByRole("dialog", { name: "Sign out everywhere?" }).getByRole("button", { name: "Sign out everywhere" }).click();
  const confirm = page.getByRole("dialog", { name: "Confirm it’s you" });
  await expect(confirm.getByText("To sign out every device")).toBeVisible();
  await confirm.getByLabel("Password").fill("wrong one");
  await confirm.getByRole("button", { name: "Confirm" }).click();
  await expect(confirm.getByText("That isn’t your password. Check it and try again.")).toBeVisible();
  await confirm.getByLabel("Password").fill(PASSWORD);
  await confirm.getByRole("button", { name: "Confirm" }).click();
  await expect(page.getByText(/^Signed out everywhere\./)).toBeVisible();
  await expect(page.getByRole("heading", { name: "Sign in to sync settings", exact: true })).toBeVisible();
});

test("a new device waits for a trusted one, then signs in only when the six digits are typed", async ({ page }) => {
  await open(page, "account", "#/settings/account");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByLabel("Email").fill("approve@example.com");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByText("Approve this sign-in on another device")).toBeVisible();
  // The new device shows no digits: the trusted device does, once it allows.
  await expect(page.getByText("418 207")).toHaveCount(0);
  await expect(page.getByText("Type the digits from your other device")).toBeVisible({ timeout: 15000 });
  await expect(page.getByText("Signed in on this device · This computer")).toHaveCount(0);
  // Wrong digits keep the request open and count the tries; the right ones finish it.
  await page.getByLabel("Digit 1 of 6").click();
  await page.keyboard.type("529318");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Those digits don’t match.")).toBeVisible();
  await expect(page.getByText("2 tries left.")).toBeVisible();
  await page.keyboard.type("418207");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Signed in on this device · This computer")).toBeVisible({ timeout: 15000 });
});

test("three wrong digits close the request", async ({ page }) => {
  await open(page, "account", "#/settings/account");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByLabel("Email").fill("approve@example.com");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByText("Type the digits from your other device")).toBeVisible({ timeout: 15000 });
  for (const answer of ["2 tries left.", "1 try left."]) {
    await page.keyboard.type("529318");
    await page.getByRole("button", { name: "Continue" }).click();
    await expect(page.getByText(answer)).toBeVisible();
  }
  await page.keyboard.type("529318");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("heading", { name: "Too many tries. This request is closed." })).toBeVisible();
  await expect(page.getByText("Signed in on this device · This computer")).toHaveCount(0);
});

test("a trusted device allows a new one only after the password, then shows the six digits", async ({ page }) => {
  await open(page, "account", "#/settings/account");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByLabel("Email").fill("dev@example.com");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByRole("button", { name: "Manage devices" }).click();
  await page.getByRole("button", { name: "Review" }).click();
  await expect(page.getByRole("dialog", { name: "New sign-in" }).getByRole("button", { name: "Don’t allow" })).toBeVisible();
  await page.getByRole("dialog", { name: "New sign-in" }).getByRole("button", { name: "Allow", exact: true }).click();
  const confirm = page.getByRole("dialog", { name: "Confirm it’s you" });
  await expect(confirm.getByText("To let iPad sign in")).toBeVisible();
  await confirm.getByLabel("Password").fill(PASSWORD);
  await confirm.getByRole("button", { name: "Confirm" }).click();
  const digits = page.getByRole("dialog", { name: "Type these digits on the new device" });
  await expect(digits.getByText("418 207")).toBeVisible();
  await digits.getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByRole("listitem", { name: "iPad asks to sign in" })).toHaveCount(0);
});

test("a computer with settings asks how to join them, shows the first sync and its summary", async ({ page }) => {
  await open(page, "account", "#/settings/account");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByLabel("Email").fill("connect@example.com");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  const choice = page.getByRole("dialog", { name: "Sync your settings?" });
  await expect(choice.getByLabel(/Combine them/)).toBeChecked();
  await choice.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByRole("dialog", { name: "Connecting your settings" })).toBeVisible();
  await expect(page.getByRole("dialog", { name: "Settings connected" })).toContainText("24 settings synced.", { timeout: 15000 });
  await page.getByRole("button", { name: "Done" }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});
