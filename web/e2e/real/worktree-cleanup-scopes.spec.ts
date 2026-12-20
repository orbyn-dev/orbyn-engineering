import { selectNative } from "../support/nativeSelect";
import { expect, test, type Page } from "@playwright/test";
import { startProject } from "./service";

const TITLE = "Automatic worktree cleanup";
// The disclosure and its nested project mode picker share the same label.
const modePicker = (page: Page) => page.getByRole("button", { name: TITLE, exact: true }).and(page.locator('[aria-haspopup="listbox"]'));
async function selectMode(page: Page, option: "Off" | "Custom" | "Inherit") {
  await modePicker(page).click();
  await page.getByRole("listbox", { name: TITLE, exact: true }).getByRole("option", { name: option, exact: true }).click();
}

/**
 * A project's cleanup mode is Off, Custom or Inherit (s-x-worktrees-cleanup-rules, #2478), with the Settled, Merged and
 * Unchanged rules under it: read-only environment values under Inherit, none under Off, their own Off or On select under Custom.
 */
async function openProject(page: Page, service: Awaited<ReturnType<typeof startProject>>["service"], projectId: string) {
  const catalog = await service.api<{ groups: { key: string; members: { project_id: string }[] }[] }>("POST", "/api/settings/project-scopes", {});
  const group = catalog.groups.find((entry) => entry.members.some((member) => member.project_id === projectId))!;
  await page.goto(`${service.page}#/settings/worktrees?project=${encodeURIComponent(group.key)}`);
  await page.getByRole("button", { name: TITLE, exact: true, expanded: false }).click();
}
const stored = (service: Awaited<ReturnType<typeof startProject>>["service"], projectId?: string) => async () =>
  (await service.api<{ key: string; value: unknown; source: string }[]>("GET", `/api/preferences${projectId ? `?project_id=${projectId}` : ""}`)).find((entry) => entry.key === "worktree_cleanup")!;

test("a project inherits the older global age, then Off and Custom save their own policy", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    await service.api("PUT", "/api/preferences", { values: { storage_cleanup: { worktree_settled_after_days: 12 }, worktree_cleanup: {} } });
    await openProject(page, service, projectId);
    const mode = modePicker(page);
    await expect(mode).toHaveText("Inherit");
    const settled = page.getByText("Settled", { exact: true }).locator("xpath=ancestor::*[@role='row'][1]");
    await expect(settled).toContainText("12 days");
    await selectMode(page, "Off");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "off" });
    await expect(mode).toHaveText("Off");
    await expect(page.getByRole("button", { name: "Settled", exact: true })).toHaveCount(0);
    // Custom from Off starts with every rule Off; turning Settled On starts from the 7 days the field offers.
    await selectMode(page, "Custom");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "custom" });
    for (const rule of ["Settled", "Merged", "Unchanged"]) await expect(page.getByRole("button", { name: rule, exact: true })).toHaveText("Off");
    await selectNative(page, "Settled", "On");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "custom", rules: { settled_after_days: 7 } });
  } finally { await service.stop(); }
});

test("worktree cleanup uses project Off, Custom and Inherit without changing environment rules", async ({ page }, info) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    const environment = { mode: "custom", rules: { settled_after_days: 12, forward: "environment" } };
    await service.api("PUT", "/api/preferences", { values: { worktree_cleanup: environment } });
    await openProject(page, service, projectId);
    const mode = modePicker(page);
    await expect(mode).toHaveText("Inherit");
    await selectMode(page, "Off");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "off" });
    expect((await stored(service)()).value).toEqual(environment);
    await selectMode(page, "Custom");
    for (const rule of ["Settled", "Merged", "Unchanged"]) await expect(page.getByRole("button", { name: rule, exact: true })).toHaveText("Off");
    await selectNative(page, "Settled", "On");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "custom", rules: { settled_after_days: 7 } });
    const days = page.getByRole("spinbutton", { name: "Settled: days", exact: true });
    await days.fill("3"); await days.press("Enter");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "custom", rules: { settled_after_days: 3 } });
    await page.screenshot({ path: info.outputPath("project-worktree-cleanup.png") });
    await selectMode(page, "Inherit");
    await expect.poll(async () => (await stored(service, projectId)()).source).toBe("global");
    expect((await stored(service)()).value).toEqual(environment);
  } finally { await service.stop(); }
});
