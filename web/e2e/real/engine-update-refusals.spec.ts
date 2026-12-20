import { expect, test, type Page } from "@playwright/test";
import { FROM, LINES, startUpdateFixture, type UpdateFixture } from "./engine-update-fixture";

/**
 * An engine update that does not go through, from the providers page against a real `orbynd`, with the same stand-ins as engine-update.spec.ts
 * (a `claude` script in a fake global `node_modules` and an `npm` on the service PATH; no network, no real Claude Code). POSIX only.
 *
 * Real: the service's update route and its answers (`502 update_failed` after an installer that exits 1, `409 engine_busy` for an engine with a
 * run), the installer process, the version probe and the confirm dialog's failure and refusal text. Covered: the failing installer leaves the engine
 * on its version and the dialog says so with Try again, Copy details and the installer's own lines; a hung run on the engine makes the update refuse
 * before the installer starts. Not covered: a timeout of the installer, an installer that succeeds but leaves the version unchanged, Codex.
 */

test.skip(process.platform === "win32", "The stand-in claude and npm are POSIX shell scripts.");
test.setTimeout(90_000);

const UPDATE = "/api/engines/claude/update";
const isUpdate = (response: { request(): { method(): string }; url(): string }) => response.request().method() === "POST" && new URL(response.url()).pathname === UPDATE;

async function openUpdateDialog(page: Page, fixture: UpdateFixture) {
  await expect.poll(async () => (await fixture.status())?.version, { timeout: 30_000 }).toBe(FROM);
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${fixture.service.page}#/settings/providers`);
  await page.getByRole("table", { name: "Providers" }).getByRole("button", { name: "Open Claude Code", exact: true }).click();
  await page.getByRole("button", { name: "Update", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Update Claude Code?" });
  await expect(dialog).toBeVisible();
  return dialog;
}

test("a failing installer leaves the engine on its version and the dialog says why", async ({ page }) => {
  const fixture = await startUpdateFixture({ fail: true });
  try {
    const dialog = await openUpdateDialog(page, fixture);
    const answered = page.waitForResponse(isUpdate);
    await dialog.getByRole("button", { name: "Update", exact: true }).click();
    const response = await answered;
    expect(response.status()).toBe(502);
    const body = (await response.json()) as { code: string; message: string };
    expect(body.code).toBe("update_failed");
    // The installer's own output travels with the refusal.
    expect(body.message).toContain("npm ERR! stand-in installer failed");
    for (const line of LINES) expect(body.message).toContain(line);
    const failure = page.getByRole("alert").filter({ hasText: "Couldn’t update Claude Code. It is still on 2.1.150." });
    await expect(failure).toContainText("The installer stopped with an error (exit status 1).");
    await expect(failure.getByRole("button", { name: "Try again", exact: true })).toBeVisible();
    await expect(failure.getByRole("button", { name: "Copy details", exact: true })).toBeVisible();
    await expect(page.getByText("npm ERR! stand-in installer failed").first()).toBeVisible();
    await expect.poll(async () => (await fixture.status())?.version).toBe(FROM);
  } finally {
    await fixture.stop();
  }
});

test("an update is refused while the engine has an active run, and the installer never starts", async ({ page }) => {
  const fixture = await startUpdateFixture();
  try {
    const thread = await fixture.service.api<{ id: string }>("POST", "/api/threads", { project_id: fixture.projectId, engine: "claude", title: "Busy" });
    const run = await fixture.service.api<{ id: string }>("POST", `/api/threads/${thread.id}/runs`, { prompt: "[hang]" });
    await expect.poll(async () => (await fixture.service.api<{ active_run: { state: string } | null }>("GET", `/api/threads/${thread.id}`)).active_run?.state, { timeout: 30_000 }).toBe("running");
    const dialog = await openUpdateDialog(page, fixture);
    const answered = page.waitForResponse(isUpdate);
    await dialog.getByRole("button", { name: "Update", exact: true }).click();
    const response = await answered;
    expect(response.status()).toBe(409);
    expect(await response.json()).toMatchObject({ code: "engine_busy", message: "claude has an active run or update" });
    await expect(page.getByRole("alert").filter({ hasText: "claude has an active run or update" })).toBeVisible();
    // Refused before the installer: none of its lines reached the dialog, and the version is unchanged.
    await expect(dialog).not.toContainText(LINES[0]!);
    expect((await fixture.status())?.version).toBe(FROM);
    // Ends the hung run before the fixture stops, through the route that exists: a rename now fails the test.
    await fixture.service.api("POST", `/api/runs/${run.id}/cancel`, {});
  } finally {
    await fixture.stop();
  }
});
