//! Retention scope/draft ownership against real orbynd and disposable data only.
import { expect, test, type Page } from "@playwright/test";
import { existsSync, mkdirSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { ProjectScopeCatalog } from "../../src/generated/ProjectScopeCatalog";
import type { ScopedPreferencesResult } from "../../src/generated/ScopedPreferencesResult";
import { startProject, type Service } from "./service";

const INITIAL = { logs_after_days: 8, browser_artifacts_after_days: 10, opaque: { keep: true } };
const logs = (page: Page) => page.getByRole("spinbutton", { name: "Delete old rotated logs in days", exact: true });
// The Delete now row opens a confirmation; its own button carries the plain label.
const deleteNow = (page: Page) => page.getByRole("button", { name: "Delete now…", exact: true });
const confirmDelete = (page: Page) => page.getByRole("dialog", { name: "Delete old files now?" }).getByRole("button", { name: "Delete now", exact: true });
const artifacts = (page: Page) => page.getByRole("spinbutton", { name: "Delete old browser artifacts in days", exact: true });
const snapshot = (service: Service) => service.api<ScopedPreferencesResult>("POST", "/api/settings/preferences/query", { scope: {}, keys: ["storage_cleanup"] });
const saved = async (service: Service) => (await snapshot(service)).rows.find((row) => row.key === "storage_cleanup")?.value;
async function fixture() {
  const { service, projectId } = await startProject();
  await service.api("PUT", "/api/preferences", { values: { storage_cleanup: INITIAL } });
  // Legacy project rows remain durable, but this environment form must never activate them.
  await service.api("PUT", `/api/projects/${projectId}/preferences`, { values: { storage_cleanup: { logs_after_days: 1, opaque: "legacy-project" } } });
  const catalog = await service.api<ProjectScopeCatalog>("POST", "/api/settings/project-scopes", {});
  const group = catalog.groups.find((entry) => entry.members.some((member) => member.project_id === projectId));
  if (!group) throw new Error("fixture group missing");
  return { service, projectId, group };
}
async function externalEdit(service: Service, patch: Record<string, unknown>) {
  const current = await snapshot(service);
  const row = current.rows.find((entry) => entry.key === "storage_cleanup");
  if (!row) throw new Error("cleanup row missing");
  await service.api("PUT", "/api/settings/preferences", { scope: {}, membership_version: current.catalog.version,
    if_match: { storage_cleanup: row.revision }, edits: { storage_cleanup: { op: "set", value: patch } } });
}

test("cleanup is environment-only and changes only its touched rule", async ({ page }, info) => {
  const { service, projectId, group } = await fixture();
  const mutations: unknown[] = [];
  const legacyWrites: string[] = [];
  const deletions: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() === "POST" && path === "/api/storage/cleanup") deletions.push(path);
    if (request.method() !== "PUT") return;
    if (path === "/api/settings/preferences") mutations.push(request.postDataJSON());
    if (path === "/api/preferences" || path === `/api/projects/${projectId}/preferences`) legacyWrites.push(path);
  });
  try {
    const project = `${service.page}#/settings/maintenance?project=${encodeURIComponent(group.key)}`;
    for (const url of [`${service.page}#/settings/maintenance`, project, `${service.page}#/settings/maintenance?project=missing-project`, `${project}&checkout=${encodeURIComponent(projectId)}`]) {
      await page.goto(url);
      await expect(page.getByRole("heading", { name: "Storage & retention", exact: true })).toBeVisible();
      await expect(logs(page)).toHaveValue("8");
      await expect(artifacts(page)).toHaveValue("10");
      await expect(deleteNow(page)).toBeEnabled();
      await expect(page.getByRole("button", { name: /^Project scope:/ })).toHaveCount(0);
    }
    expect(await saved(service)).toEqual(INITIAL);
    expect(mutations).toEqual([]);
    // Edit from the checkout link to prove it cannot redirect this environment write.
    await expect(page.getByRole("button", { name: "Preview", exact: true })).toHaveCount(0);
    await expect(page.getByLabel("Worktrees, days after settling", { exact: true })).toHaveCount(0);
    await logs(page).fill("5");
    await logs(page).press("Enter");
    await expect.poll(() => saved(service)).toEqual({ ...INITIAL, logs_after_days: 5 });
    await expect(logs(page)).toBeEnabled();
    // An empty days field is the rule's Off state; there is no switch.
    await logs(page).fill("");
    await logs(page).press("Enter");
    await expect.poll(() => saved(service)).toEqual({ ...INITIAL, logs_after_days: null });
    await expect(logs(page)).toHaveValue("");
    await expect(logs(page)).toBeEnabled();
    await logs(page).fill("8");
    await logs(page).press("Enter");
    await expect(logs(page)).toHaveValue("8");
    await expect.poll(() => saved(service)).toEqual(INITIAL);
    expect(mutations).toEqual([5, null, 8].map((value) => expect.objectContaining({ scope: {}, membership_version: expect.any(String),
      if_match: { storage_cleanup: expect.any(String) }, edits: { storage_cleanup: { op: "set", value: { logs_after_days: value } } } })));
    expect(legacyWrites).toEqual([]);
    expect(deletions).toEqual([]);
    const legacy = await service.api<{ key: string; project_id: string | null; value: unknown }[]>("GET", `/api/preferences?project_id=${projectId}`);
    expect(legacy.find((entry) => entry.key === "storage_cleanup")?.value).toEqual({ logs_after_days: 1, opaque: "legacy-project" });
    await page.getByRole("heading", { name: "Storage & retention", exact: true }).scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("environment-cleanup.png") });
    await deleteNow(page).scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("environment-cleanup-action.png") });
  } finally { await service.stop(); }
});

test("stale retention edits keep the draft and preserve concurrent fields", async ({ page }) => {
  const { service } = await fixture();
  try {
    await page.goto(`${service.page}#/settings/maintenance`);
    await expect(logs(page)).toHaveValue("8");
    await artifacts(page).fill("11");
    await artifacts(page).fill("10"); // Restoring a field relinquishes that draft.
    await logs(page).fill("5");
    await externalEdit(service, { logs_after_days: null, browser_artifacts_after_days: 21, opaque: { keep: "external" } });
    const conflict = page.waitForResponse((response) => response.request().method() === "PUT" && new URL(response.url()).pathname === "/api/settings/preferences");
    await logs(page).blur();
    expect((await conflict).status()).toBe(409);
    await expect(logs(page)).toHaveValue("5");
    await expect(artifacts(page)).toHaveValue("21");
    expect(await saved(service)).toEqual({ ...INITIAL, logs_after_days: null, browser_artifacts_after_days: 21, opaque: { keep: "external" } });
    await expect(logs(page)).toBeEnabled();
    await expect(deleteNow(page)).toBeDisabled();
    await logs(page).focus();
    await logs(page).press("Enter");
    await expect.poll(() => saved(service)).toEqual({ logs_after_days: 5, browser_artifacts_after_days: 21, opaque: { keep: "external" } });
    await expect(deleteNow(page)).toBeEnabled();
  } finally { await service.stop(); }
});

// Maintenance ignores project query changes. Visit a scoped section to unmount the
// old form without reloading the document and cancelling its pending request.
async function leaveMaintenance(page: Page, key: string) {
  await page.evaluate((hash) => { location.hash = hash; }, `#/settings/projects?project=${encodeURIComponent(key)}`);
  await expect(page.getByRole("button", { name: "Back to All projects", exact: true })).toBeEnabled();
  await expect(logs(page)).toHaveCount(0);
  await expect(deleteNow(page)).toHaveCount(0);
  await page.getByRole("navigation", { name: "Settings sections" }).getByRole("link", { name: "System", exact: true }).click();
}

test("a delayed cleanup setting response cannot replace a new environment draft", async ({ page }) => {
  const { service, group } = await fixture();
  let release = () => {};
  let committed = () => {};
  const held = new Promise<void>((resolve) => { release = resolve; });
  const written = new Promise<void>((resolve) => { committed = resolve; });
  let first = true;
  const oldResponse = page.waitForResponse((response) => response.request().method() === "PUT" && new URL(response.url()).pathname === "/api/settings/preferences");
  await page.route("**/api/settings/preferences", async (route) => {
    if (route.request().method() !== "PUT" || !first) { await route.continue(); return; }
    first = false;
    const response = await route.fetch();
    committed();
    await held;
    await route.fulfill({ response });
  });
  try {
    await page.goto(`${service.page}#/settings/maintenance`);
    await logs(page).fill("5");
    await logs(page).blur();
    await written;
    await leaveMaintenance(page, group.key);
    await expect(logs(page)).toHaveValue("5");
    await logs(page).fill("12");
    release();
    const delivered = await oldResponse;
    expect(delivered.ok()).toBe(true);
    expect(await delivered.finished()).toBeNull();
    await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
    await expect(logs(page)).toHaveValue("12");
    expect(await saved(service)).toEqual({ ...INITIAL, logs_after_days: 5 });
    await logs(page).press("Enter");
    await expect.poll(() => saved(service)).toEqual({ ...INITIAL, logs_after_days: 12 });
  } finally { release(); await service.stop(); }
});


test("a delayed deletion response cannot replace a later environment report", async ({ page }) => {
  const { service, group } = await fixture();
  const folder = join(service.dataDir, "logs");
  mkdirSync(folder, { recursive: true });
  const expired = (name: string) => {
    const path = join(folder, name);
    writeFileSync(path, "disposable cleanup fixture");
    const old = new Date(Date.now() - 10 * 86_400_000);
    utimesSync(path, old, old);
    return path;
  };
  const firstFile = expired("first-private.log");
  let release = () => {};
  let committed = () => {};
  const held = new Promise<void>((resolve) => { release = resolve; });
  const written = new Promise<void>((resolve) => { committed = resolve; });
  let first = true;
  await page.route("**/api/storage/cleanup", async (route) => {
    if (route.request().method() !== "POST" || !first) { await route.continue(); return; }
    first = false;
    const response = await route.fetch();
    committed();
    await held;
    await route.fulfill({ response });
  });
  try {
    await page.goto(`${service.page}#/settings/maintenance`);
    await deleteNow(page).click();
    await confirmDelete(page).click();
    await written;
    expect(existsSync(firstFile)).toBe(false);
    await leaveMaintenance(page, group.key);
    await expect(deleteNow(page)).toBeVisible();
    const secondFile = expired("second-private.log");
    await deleteNow(page).click();
    await confirmDelete(page).click();
    await expect.poll(() => existsSync(secondFile)).toBe(false);
    await expect(deleteNow(page)).toBeEnabled();
    await page.getByRole("button", { name: "Last run", exact: true }).click();
    const report = page.getByRole("list", { name: "Cleanup report" });
    await expect(report).toContainText("second-private.log");
    // Arm only after the second deletion has reported, so its response cannot satisfy this wait.
    const oldResponse = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/storage/cleanup");
    release();
    const delivered = await oldResponse;
    expect(delivered.ok()).toBe(true);
    expect(await delivered.finished()).toBeNull();
    await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
    await expect(report).toContainText("second-private.log");
    await expect(report).not.toContainText("first-private.log");
  } finally { release(); await service.stop(); }
});


test("Delete now reflects explicit worktree policy and preserves legacy isolation", async ({ page }) => {
  // Seven seeds, each with a navigation and a reload, take about 30 s on their own, which is the default budget.
  test.setTimeout(90_000);
  const { service, projectId } = await fixture();
  const button = deleteNow(page);
  const seed = async (environment: unknown, project: unknown, legacyAge: number | null = 0) => {
    await service.api("PUT", "/api/preferences", { values: { storage_cleanup: { logs_after_days: null, browser_artifacts_after_days: null,
      worktree_settled_after_days: legacyAge }, worktree_cleanup: environment } });
    await service.api("PUT", `/api/projects/${projectId}/preferences`, { values: { worktree_cleanup: project,
      storage_cleanup: { worktree_settled_after_days: 0, logs_after_days: 1 } } });
    await page.goto(`${service.page}#/settings/maintenance`);
    await page.reload();
    await expect(logs(page)).toBeVisible();
  };
  try {
    await seed({ mode: "off" }, {});
    await expect(button).toBeDisabled(); // Explicit environment Off suppresses legacy global0.
    await seed({ mode: "off" }, { mode: "custom", rules: { settled_after_days: 0 } });
    await expect(button).toBeEnabled(); // A project can enable immediate cleanup independently.
    await logs(page).fill("8");
    await logs(page).press("Enter");
    await expect(logs(page)).toHaveValue("8");
    await expect(logs(page)).toBeEnabled();
    await logs(page).fill("");
    await logs(page).press("Enter");
    await expect(logs(page)).toHaveValue("");
    await expect(button).toBeEnabled(); // A retention patch must preserve the other queried policy row.
    await seed({ mode: "off" }, { mode: "off" });
    await expect(button).toBeDisabled();
    await seed({ mode: "custom", rules: { settled_after_days: null } }, {});
    await expect(button).toBeDisabled(); // Custom Off also suppresses legacy global0.
    await seed({}, {});
    await expect(button).toBeEnabled(); // Empty environment policy preserves global0 runtime semantics.
    await seed({}, {}, null);
    await expect(button).toBeDisabled(); // Legacy project storage_cleanup rows do not activate cleanup.
  } finally { await service.stop(); }
});
