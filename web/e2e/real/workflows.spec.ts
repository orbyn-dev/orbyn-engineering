import { expect, test, type Page } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { desktopPerson } from "./desktop-person";
import { openDetails, openExplorer, openPanelTab, send, settled, startProject, threadIdOf, toggleTerminal, type Service } from "./service";

/** Smaller flows that cross the UI and the service: presets, servers, scripts, editors, stops. */
// The fake engine sits beside the service binary the run uses (ORBYN_BIN, as service.ts resolves it), wherever cargo put it.
const BIN = process.env.ORBYN_BIN ?? resolve(import.meta.dirname, "../../../target/debug/orbynd");
const FAKE = resolve(BIN, `../orbyn-fake-engine${process.platform === "win32" ? ".exe" : ""}`);

let service: Service;
let projectId = "";
let engine = "";

const thread = (title: string, extra: object = {}) =>
  service.api<{ id: string; cwd: string; worktree: { base: string; branch: string } | null }>("POST", "/api/threads", {
    project_id: projectId,
    engine,
    title,
    model: null,
    worktree: null,
    skill_profile: null,
    ...extra,
  });
const row = (page: Page, title: string) => page.locator("li[data-thread-item]").filter({ hasText: title });

/**
 * A stand-in `code` editor on the service's PATH that records its arguments. Windows cannot run the shebang script the
 * Unix branch writes, so it gets an npm-style `.cmd` shim beside a Node script the service follows without a shell.
 */
function standInEditor(): string {
  const log = join(service.binDir, "code-calls");
  const script = `import { appendFileSync } from "node:fs";\nappendFileSync(${JSON.stringify(log)}, process.argv.slice(2).join(" ") + "\\n");\n`;
  if (process.platform === "win32") {
    writeFileSync(join(service.binDir, "code.mjs"), script);
    writeFileSync(join(service.binDir, "code.cmd"), '@echo off\r\nnode "%~dp0\\code.mjs" %*\r\n');
  } else {
    writeFileSync(join(service.binDir, "code"), `#!/usr/bin/env node\n${script}`, { mode: 0o755 });
  }
  return log;
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ fakeEngines: true, forge: true, parentStdin: true }));
  engine = (await service.api<{ id: string }[]>("GET", "/api/engines")).find((entry) => entry.id === "codex")?.id ?? "";
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

test("a snooze preset joins the thread menu, and a message wakes a snoozed thread", async ({ page }) => {
  const made = await thread("Snoozy");
  const current = await service.api<{ snooze_presets: { label: string; minutes: number }[] }>("GET", "/api/settings");
  await service.api("PUT", "/api/settings", {
    ...current,
    snooze_presets: [...current.snooze_presets, { label: "After lunch", minutes: 90 }],
  });
  // The context menu snapshots the presets when it opens.
  const settings = page.waitForResponse(response => new URL(response.url()).pathname === "/api/settings" && response.ok());
  await page.goto(`${service.page}#/threads/${made.id}`);
  const loaded = await settings;
  expect((await loaded.json()).snooze_presets).toContainEqual({ label: "After lunch", minutes: 90 });
  await row(page, "Snoozy").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Snooze" }).click();
  await page.getByRole("menuitem", { name: "After lunch" }).click();
  await expect.poll(async () => (await service.api<{ lifecycle: { snoozed_until: string | null } }>("GET", `/api/threads/${made.id}`)).lifecycle.snoozed_until).not.toBeNull();

  await page.goto(`${service.page}#/threads/${made.id}`);
  await expect(page.getByRole("heading", { name: "Snoozy" })).toBeVisible();
  await send(page, "wake up");
  await settled(service, made.id);
  await expect.poll(async () => (await service.api<{ lifecycle: { snoozed_until: string | null } }>("GET", `/api/threads/${made.id}`)).lifecycle.snoozed_until).toBeNull();
});

test("a snoozed row wakes from its own button", async ({ page }) => {
  const made = await thread("Sleeper");
  const later = new Date(Date.now() + 3_600_000).toISOString();
  await service.api("PATCH", `/api/threads/${made.id}`, { snoozed_until: later });
  await page.goto(service.page);
  await row(page, "Sleeper").hover();
  await row(page, "Sleeper").getByRole("button", { name: "Wake chat now" }).click();
  await expect.poll(async () => (await service.api<{ lifecycle: { snoozed_until: string | null } }>("GET", `/api/threads/${made.id}`)).lifecycle.snoozed_until).toBeNull();
});

test("a server from this checkout is listed and can be stopped", async ({ page }) => {
  const made = await thread("Servers");
  const server = spawn(process.execPath, ["-e", "require('http').createServer((_,r)=>r.end('ok')).listen(0,'127.0.0.1');setTimeout(()=>{},60000)"], { cwd: made.cwd, stdio: "ignore" });
  // The route lists every loopback listener on the machine: one whose folder the OS will not name is shown with
  // in_checkout false and cannot be stopped. The server this test started is the row in this thread's checkout.
  const inCheckout = async () =>
    (await service.api<{ in_checkout: boolean }[]>("GET", `/api/threads/${made.id}/servers`)).filter((row) => row.in_checkout);
  await expect.poll(async () => (await inCheckout()).length, { timeout: 15_000 }).toBeGreaterThan(0);
  await page.goto(`${service.page}#/threads/${made.id}`);
  await openPanelTab(page, "Browser");
  await page.getByRole("button", { name: /^Stop localhost:/ }).click();
  await expect.poll(() => server.exitCode ?? server.signalCode, { timeout: 15_000 }).not.toBeNull();
  await expect.poll(async () => (await inCheckout()).length).toBe(0);
});

test("a project script runs in its own terminal, and a watch-only terminal sends nothing", async ({ page }) => {
  const made = await thread("Scripts");
  writeFileSync(join(made.cwd, "orbyn.json"), JSON.stringify({ scripts: [{ name: "Say hi", command: "echo from-the-script" }] }));
  await page.goto(`${service.page}#/threads/${made.id}`);
  await toggleTerminal(page);
  await page.getByRole("button", { name: "Run a script" }).click();
  await page.getByRole("menuitem", { name: "Say hi" }).click();
  await expect.poll(async () => {
    const list = await service.api<{ id: string; script: string | null }[]>("GET", `/api/threads/${made.id}/terminals`);
    const script = list.find((entry) => entry.script === "Say hi");
    if (!script) return "";
    return (await service.api<{ text: string }>("GET", `/api/threads/${made.id}/terminals/${script.id}/scrollback`)).text;
  }).toContain("from-the-script");

  const menu = page.getByRole("button", { name: "Terminal menu" });
  const watch = page.getByRole("menuitemcheckbox", { name: "Watch only" });
  await menu.click();
  await expect(watch).not.toBeChecked();
  await watch.click();
  await menu.click();
  await expect(watch).toBeChecked();
  await page.keyboard.press("Escape");
  await page.locator(".xterm").first().click();
  await page.keyboard.type("echo not-sent\n");
  await page.waitForTimeout(300);
  const list = await service.api<{ id: string }[]>("GET", `/api/threads/${made.id}/terminals`);
  for (const entry of list) {
    const back = await service.api<{ text: string }>("GET", `/api/threads/${made.id}/terminals/${entry.id}/scrollback`);
    expect(back.text).not.toContain("not-sent");
  }
});

test("Rescan asks the hosts again, and shows the signed-in state", async ({ page }) => {
  await page.goto(`${service.page}#/settings/source-control?tab=forges`);
  // Every host's command line is asked, and a missing one can take a while to say so.
  await expect(page.locator(".set-host").filter({ hasText: "GitHub" })).toContainText("Signed in", { timeout: 25_000 });
  const before = service.ghCalls().filter((call) => call[0] === "auth").length;
  await page.getByRole("button", { name: "Rescan" }).click();
  await expect.poll(() => service.ghCalls().filter((call) => call[0] === "auth").length).toBeGreaterThan(before);
});

test("a new worktree starts from the base the draft names", async ({ page }) => {
  execFileSync("git", ["branch", "release", "main"], { cwd: service.repo });
  execFileSync("git", ["switch", "-q", "release"], { cwd: service.repo });
  execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "On release"], { cwd: service.repo });
  execFileSync("git", ["switch", "-q", "main"], { cwd: service.repo });
  await page.goto(`${service.page}#/new/${projectId}`);
  await page.getByRole("button", { name: "Current checkout" }).click();
  await page.getByRole("menuitem", { name: "New worktree" }).or(page.getByRole("menuitemradio", { name: "New worktree" })).first().click();
  await page.getByLabel("Worktree purpose").fill("from-release");
  await page.getByLabel("Base branch").fill("release");
  await send(page, "start here");
  await expect(page).toHaveURL(/#\/threads\//);
  const made = await service.api<{ cwd: string; worktree: { base: string } | null }>("GET", `/api/threads/${threadIdOf(page)}`);
  const tip = execFileSync("git", ["rev-parse", "release"], { cwd: service.repo, encoding: "utf8" }).trim();
  expect(made.worktree?.base).toBe(tip);
  await settled(service, threadIdOf(page));
});

test("the editor menu lists what's installed and opens the chosen one", async ({ page }) => {
  const log = standInEditor();
  const made = await thread("Editors");
  // The two-line Tools result can arrive while the editor picker is already open.
  let releaseTools!: () => void;
  const toolsReady = new Promise<void>((resolve) => { releaseTools = resolve; });
  await page.route(`**/api/threads/${made.id}/tools`, async (route) => {
    await toolsReady;
    await route.continue();
  });
  await page.goto(`${service.page}#/threads/${made.id}`);
  const card = await openDetails(page);
  try {
    await card.getByRole("button", { name: "Choose editor" }).click();
    await expect(page.getByRole("menu", { name: "Open in", exact: true })).toBeVisible();
  } finally {
    releaseTools();
  }
  await expect(card.getByRole("button", { name: "Tools", exact: true })).toContainText("ready");
  await page.getByRole("menuitem", { name: "VS Code" }).or(page.getByRole("menuitemradio", { name: "VS Code" })).first().click();
  await expect.poll(() => existsSync(log)).toBe(true);
  expect(readFileSync(log, "utf8")).toContain(".");
  await expect(card.getByRole("button", { name: /^Open in an outside editor/ })).toHaveAttribute("title", "Open in VS Code");
});

test("a Code file opens in the chosen editor and attaches to the current Chat draft by menu or drop", async ({ page }) => {
  const log = standInEditor();
  await desktopPerson(page, service.personKey ?? "");
  const made = await thread("File menu");
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${made.id}`);
  const draft = page.getByRole("textbox", { name: /^Message/ }).first();
  await draft.fill("Review this");
  const tree = await openExplorer(page, service.repo);
  const file = tree.locator('.code-row[title="README.md"]');
  await file.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Open in editor" }).click();
  await expect.poll(() => (existsSync(log) ? readFileSync(log, "utf8") : "")).toContain("README.md");
  await file.focus();
  await file.press("Shift+F10");
  await page.getByRole("menuitem", { name: "Add to Chat" }).click();
  const chips = page.getByRole("list", { name: "Context chips" });
  await expect(chips).toContainText("README.md");
  await expect(draft).toHaveValue("Review this");
  await chips.getByRole("button", { name: "Remove file chip" }).click();
  await openExplorer(page, service.repo);
  const chat = page.getByRole("group", { name: "Workspace mode" }).getByRole("button", { name: "Chat", exact: true });
  await file.dragTo(chat);
  await expect(chips).toContainText("README.md");
  await expect(chips.getByRole("listitem")).toHaveCount(1);
  await expect(draft).toHaveValue("Review this");
  expect(threadIdOf(page)).toBe(made.id);
  expect((await service.api<{ active_run: unknown }>("GET", `/api/threads/${made.id}`)).active_run).toBeNull();
});

test("stopping a parent stops the child it delegated to", async ({ page }) => {
  const parent = await thread("Parent");
  await page.goto(`${service.page}#/threads/${parent.id}`);
  await send(page, "[hang]");
  await expect(page.getByRole("button", { name: "Stop" })).toBeVisible({ timeout: 15_000 });
  const child = await service.api<{ id: string }>("POST", `/api/threads/${parent.id}/delegate`, { prompt: "[hang]" });
  await expect.poll(async () => (await service.api<{ active_run: unknown }>("GET", `/api/threads/${child.id}`)).active_run).not.toBeNull();
  await page.getByRole("button", { name: "Stop" }).click();
  await expect.poll(async () => (await service.api<{ active_run: unknown }>("GET", `/api/threads/${parent.id}`)).active_run, { timeout: 15_000 }).toBeNull();
  await expect.poll(async () => (await service.api<{ active_run: unknown; last_run_state: unknown }>("GET", `/api/threads/${child.id}`)).active_run, { timeout: 15_000 }).toBeNull();
  await page.goto(`${service.page}#/threads/${child.id}`);
  await expect(page.getByText("Runs on its own")).toBeVisible();
});

test("a local ACP command becomes a provider", async ({ page }) => {
  await page.goto(`${service.page}#/settings/providers`);
  await page.getByRole("button", { name: "Add provider" }).click();
  await page.getByRole("button", { name: "Add custom command", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Add a local ACP command", exact: true });
  await dialog.getByLabel("Executable").fill(FAKE);
  await dialog.getByRole("textbox", { name: "Arguments", exact: true }).fill("acp");
  await dialog.getByRole("textbox", { name: "Display name", exact: true }).fill("House agent");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  // A local ACP command is listed as a provider with the program it runs; only the claude, codex and opencode families
  // have a detail page, so the provider's row is where a saved instance appears.
  const providers = page.getByRole("table", { name: "Providers" });
  await expect(providers.getByRole("row").filter({ hasText: "House agent" })).toContainText("via ACP", { timeout: 15_000 });
  // The service resolved the platform binary and lists the saved instance as installed; its own path is what the person typed.
  const saved = (await service.api<{ name: string; installed: boolean; path: string | null; instance_of?: string }[]>("GET", "/api/engines"))
    .find((entry) => entry.name === "House agent");
  expect(saved).toMatchObject({ installed: true, instance_of: "_local_acp" });
  expect(saved?.path?.toLowerCase()).toBe(FAKE.toLowerCase());
  await page.goto(`${service.page}#/settings/providers`);
  await page.locator(".settings-main").getByRole("button", { name: /^Advanced/ }).click();
  await expect(page.getByRole("switch", { name: "Check providers for updates" })).toBeVisible();
  await expect(page.getByRole("switch", { name: "Prefer saved logins", exact: true })).toBeVisible();
});

test("a new project starts with a README and a first commit", async ({ page }) => {
  await page.goto(service.page);
  await page.getByRole("button", { name: "Add project" }).click();
  await page.getByRole("option", { name: /New project/ }).or(page.getByRole("button", { name: /New project/ })).first().click();
  await page.getByRole("textbox").last().fill("fresh-thing");
  await page.keyboard.press("Enter");
  await expect
    .poll(async () => (await service.api<{ name: string; path: string }[]>("GET", "/api/projects")).find((project) => project.name === "fresh-thing")?.path, { timeout: 15_000 })
    .toBeTruthy();
  const made = (await service.api<{ name: string; path: string }[]>("GET", "/api/projects")).find((project) => project.name === "fresh-thing");
  expect(existsSync(join(made?.path ?? "", "README.md"))).toBe(true);
  expect(execFileSync("git", ["log", "--oneline"], { cwd: made?.path, encoding: "utf8" }).trim()).not.toBe("");
});
