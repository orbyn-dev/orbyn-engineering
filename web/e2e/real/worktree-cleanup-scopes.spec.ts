import { expect, test } from "@playwright/test";
import { startProject } from "./service";

const TITLE = "Automatic worktree cleanup";

/**
 * A project's cleanup mode is Off, Custom or Inherit (s-x-worktrees-cleanup-rules, #2478), with the Settled, Merged and
 * Unchanged rules under it: read-only environment values under Inherit, none under Off, their own Off or On select under Custom.
 */
async function openProject(page: import("@playwright/test").Page, service: Awaited<ReturnType<typeof startProject>>["service"], projectId: string) {
  const catalog = await service.api<{ groups: { key: string; members: { project_id: string }[] }[] }>("POST", "/api/settings/project-scopes", {});
  const group = catalog.groups.find((entry) => entry.members.some((member) => member.project_id === projectId))!;
  await page.goto(`${service.page}#/settings/worktrees?project=${encodeURIComponent(group.key)}`);
}
const stored = (service: Awaited<ReturnType<typeof startProject>>["service"], projectId?: string) => async () =>
  (await service.api<{ key: string; value: unknown; source: string }[]>("GET", `/api/preferences${projectId ? `?project_id=${projectId}` : ""}`)).find((entry) => entry.key === "worktree_cleanup")!;

test("a project inherits the older global age, then Off and Custom save their own policy", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    await service.api("PUT", "/api/preferences", { values: { storage_cleanup: { worktree_settled_after_days: 12 }, worktree_cleanup: {} } });
    await openProject(page, service, projectId);
    const mode = page.getByRole("combobox", { name: TITLE, exact: true });
    await expect(mode).toHaveValue("inherit");
    const settled = page.getByText("Settled", { exact: true }).locator("xpath=ancestor::*[@role='row'][1]");
    await expect(settled).toContainText("12 days");
    await mode.selectOption("off");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "off" });
    await expect(mode).toHaveValue("off");
    await expect(page.getByRole("combobox", { name: "Settled", exact: true })).toHaveCount(0);
    // Custom from Off starts with every rule Off; turning Settled On starts from the 7 days the field offers.
    await mode.selectOption("custom");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "custom" });
    for (const rule of ["Settled", "Merged", "Unchanged"]) await expect(page.getByRole("combobox", { name: rule, exact: true })).toHaveValue("off");
    await page.getByRole("combobox", { name: "Settled", exact: true }).selectOption("on");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "custom", rules: { settled_after_days: 7 } });
  } finally { await service.stop(); }
});

test("worktree cleanup uses project Off, Custom and Inherit without changing environment rules", async ({ page }, info) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    const environment = { mode: "custom", rules: { settled_after_days: 12, forward: "environment" } };
    await service.api("PUT", "/api/preferences", { values: { worktree_cleanup: environment } });
    await openProject(page, service, projectId);
    const mode = page.getByRole("combobox", { name: TITLE, exact: true });
    await expect(mode).toHaveValue("inherit");
    await mode.selectOption("off");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "off" });
    expect((await stored(service)()).value).toEqual(environment);
    await mode.selectOption("custom");
    for (const rule of ["Settled", "Merged", "Unchanged"]) await expect(page.getByRole("combobox", { name: rule, exact: true })).toHaveValue("off");
    const settled = page.getByRole("combobox", { name: "Settled", exact: true });
    await settled.selectOption("on");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "custom", rules: { settled_after_days: 7 } });
    const days = page.getByRole("spinbutton", { name: "Settled: days", exact: true });
    await days.fill("3"); await days.press("Enter");
    await expect.poll(async () => (await stored(service, projectId)()).value).toMatchObject({ mode: "custom", rules: { settled_after_days: 3 } });
    await page.screenshot({ path: info.outputPath("project-worktree-cleanup.png") });
    await mode.selectOption("inherit");
    await expect.poll(async () => (await stored(service, projectId)()).source).toBe("global");
    expect((await stored(service)()).value).toEqual(environment);
  } finally { await service.stop(); }
});
