import { expect, test, type Page } from "@playwright/test";

/**
 * A held command against the mock in the global Inbox (`#/crew/inbox`, with `#/crew/approvals` redirecting there).
 * Approving once is the desktop app's native dialog, which a browser cannot show, so a spec fakes the shell's side in the
 * page: the service says it started the app, and the window's bridge answers `crew_presence` as a person would (a random
 * nonce) or as the shell refuses (a code). The clicks are real, so `isTrusted` is the browser's own.
 */
const ORDERS = /DELETE FROM orders/;

type Seen = { calls: [string, Record<string, unknown> | undefined][]; clicks: { detail: number; trusted: boolean }[] };

// Global Inbox combines this fixture's three chat approvals with the remaining held commands.
async function expectApprovals(page: Page, held: number) {
  const list = page.getByRole("list", { name: "Needs you" });
  await expect(page.getByRole("button", { name: `Approvals ${3 + held}`, exact: true })).toBeVisible();
  await expect(list.getByRole("button", { name: /^Open thread:/ })).toHaveCount(3);
  await expect(list.getByRole("button", { name: /^Approve:/ })).toHaveCount(held);
}

async function open(page: Page, scenario: string, shell: "app" | "browser" | { refuse: string } = "app") {
  await page.route("**/api/shell", (route) => route.fulfill({ json: { attached: shell !== "browser", windows: 1, facts: {}, background: { paused: false, rule: null, profile: "balanced" } } }));
  await page.addInitScript((how) => {
    const seen = { calls: [] as unknown[], clicks: [] as unknown[] };
    (window as unknown as { __seen: unknown }).__seen = seen;
    window.addEventListener("click", (event) => seen.clicks.push({ detail: event.detail, trusted: event.isTrusted }), true);
    if (how === "browser") return;
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      invoke: async (command: string, args?: Record<string, unknown>) => {
        if (command === "crew_presence" || command === "person_key") {
          seen.calls.push([command, args]);
        }
        if (command === "person_key") return "mock-person-key";
        if (command !== "crew_presence") return undefined;
        if (typeof how === "object") throw how.refuse;
        return Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, "0")).join("");
      },
    };
  }, shell);
  await page.goto(`/__mock/scenario/${scenario}`);
  await page.goto("/#/crew/approvals");
  await expect(page).toHaveURL(/#\/crew\/inbox$/);
  await expectApprovals(page, 3);
}

const seen = (page: Page) => page.evaluate(() => (window as unknown as { __seen: unknown }).__seen as Seen);

const row = (page: Page, command: RegExp) =>
  page.getByRole("list", { name: "Needs you" }).getByRole("listitem").filter({ hasText: command });

test("a click on Approve in Inbox asks the shell once with the hold id, then removes the row", async ({ page }) => {
  await open(page, "crew-held");
  const orders = row(page, ORDERS);
  await expect(orders.getByRole("button")).toHaveText(["Approve", "Deny"]);
  const sent = page.waitForRequest((request) => request.url().endsWith("/hold-orders/approve-once"));
  await orders.getByRole("button", { name: /^Approve/ }).click();
  // The nonce the shell made goes in the header (the mock answers 403 presence_required without it).
  expect((await sent).headers()["x-orbyn-confirm"]).toMatch(/^[0-9a-f]{32}$/);
  await expectApprovals(page, 2);
  await expect(orders).toHaveCount(0);
  const { calls, clicks } = await seen(page);
  expect(calls).toEqual([["crew_presence", { holdId: "hold-orders" }], ["person_key", undefined]]);
  // The browser's own click on a mouse press is trusted and counts a press.
  expect(clicks.some((click) => click.trusted && click.detail >= 1)).toBe(true);
});

test("a click a script makes calls nothing, and neither does a key on the row", async ({ page }) => {
  await open(page, "crew-held");
  const orders = row(page, ORDERS);
  const button = orders.getByRole("button", { name: /^Approve/ });
  await button.evaluate((element) => {
    element.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    (element as HTMLButtonElement).click();
  });
  await orders.focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Space");
  expect((await seen(page)).calls).toEqual([]);
  await expect(orders).toBeVisible();
});

test("pressing the focused Approve button with the keyboard is a trusted click with detail 0", async ({ page }) => {
  await open(page, "crew-held");
  const orders = row(page, ORDERS);
  await orders.getByRole("button", { name: /^Approve/ }).focus();
  await page.keyboard.press("Enter");
  await expectApprovals(page, 2);
  const { calls, clicks } = await seen(page);
  expect(calls).toEqual([["crew_presence", { holdId: "hold-orders" }], ["person_key", undefined]]);
  // How a keyboard press reports, measured here in Chromium: a real mouse press has detail 1 or more.
  expect(clicks.filter((click) => click.trusted).map((click) => click.detail)).toContain(0);
});

test("a refusal from the shell says it could not confirm it was you, the row stays held and nothing is retried", async ({ page }) => {
  await open(page, "crew-held", { refuse: "presence_refused:mismatch" });
  const orders = row(page, ORDERS);
  await orders.getByRole("button", { name: /^Approve/ }).click();
  await expect(page.getByRole("alert")).toContainText("Orbyn couldn’t confirm it was you. Try again from the desktop app.");
  await expect(page.getByRole("alert")).toContainText("Nothing ran. The command is still held.");
  await expect(orders.getByRole("button")).toHaveText(["Approve", "Deny"]);
  await page.waitForTimeout(300);
  expect((await seen(page)).calls).toHaveLength(1);
  await expectApprovals(page, 3);
});

test("cancelling the dialog says nothing", async ({ page }) => {
  await open(page, "crew-held", { refuse: "cancelled" });
  const orders = row(page, ORDERS);
  await orders.getByRole("button", { name: /^Approve/ }).click();
  await expect.poll(async () => (await seen(page)).calls.length).toBe(1);
  await expect(orders.getByRole("button", { name: /^Approve/ })).toBeEnabled();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(orders).toBeVisible();
});

test("in a browser tab Approve is disabled with desktop-only reason, and Deny works", async ({ page }) => {
  await open(page, "crew-held", "browser");
  const orders = row(page, ORDERS);
  const approve = orders.getByRole("button", { name: /^Approve/ });
  await expect(approve).toBeDisabled();
  await expect(approve).toHaveAttribute("title", "Approving once needs the Orbyn desktop app.");
  await orders.getByRole("button", { name: /^Deny/ }).click();
  await expectApprovals(page, 2);
});

test("Deny needs no confirmation", async ({ page }) => {
  await open(page, "crew-held");
  const sessions = row(page, /DELETE FROM sessions/);
  await sessions.getByRole("button", { name: /^Deny/ }).click();
  await expectApprovals(page, 2);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(sessions).toHaveCount(0);

  const s3 = row(page, /aws s3 rb/);
  await s3.getByRole("button", { name: /^Deny/ }).click();
  await expectApprovals(page, 1);
  await expect(s3).toHaveCount(0);
});

test("a request that expired leaves the Inbox list after the reload", async ({ page }) => {
  await open(page, "crew-held-expired");
  const orders = row(page, ORDERS);
  await orders.getByRole("button", { name: /^Approve/ }).click();
  await expectApprovals(page, 2);
  await expect(orders).toHaveCount(0);
});

test("a request decided elsewhere drops from the Inbox list after the reload", async ({ page }) => {
  await open(page, "crew-held-race");
  const orders = row(page, ORDERS);
  await orders.getByRole("button", { name: /^Deny/ }).click();
  await expectApprovals(page, 2);
  await expect(orders).toHaveCount(0);
});

test("the Inbox fits a 320 px panel without a sideways scroll", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 700 });
  await open(page, "crew-held");
  await expect(row(page, ORDERS).getByRole("button", { name: /^Deny/ })).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
});
