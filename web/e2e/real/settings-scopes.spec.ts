import { expect, test, type Route } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { startService } from "./service";
import type { ProjectScopeCatalog } from "../../src/generated/ProjectScopeCatalog";
import type { ScopedPreferencesQuery } from "../../src/generated/ScopedPreferencesQuery";
import type { ScopedPreferencesResult } from "../../src/generated/ScopedPreferencesResult";

test("logical project settings resolve Mixed and reset explicit overrides through real orbynd", async ({ page }, info) => {
  // Two projects, four scope changes and two reloads against its own service; alone it takes about 25 s of the default 30.
  test.setTimeout(90_000);
  const service = await startService();
  try {
    await service.api("POST", "/api/workspace/setup", {});
    const projects: { id: string; path: string }[] = [];
    for (const name of ["scope-one", "scope-two"]) {
      const project = await service.api<{ id: string; path: string }>("POST", "/api/projects/create", { name, readme: true });
      execFileSync("git", ["-C", project.path, "config", "--local", "remote.origin.url", "https://fixture.invalid/Owner/Scoped.git"], { stdio: "ignore" });
      projects.push(project);
    }
    const [one, two] = projects;
    if (!one || !two) throw new Error("Both fixture projects are required");
    writeFileSync(join(one.path, "orbyn.json"), '{"defaultThreadEnvMode":"worktree"}\n');
    await service.api("PUT", `/api/projects/${one.id}/preferences`, { values: { branch_name_prefix: "left" } });
    await service.api("PUT", `/api/projects/${two.id}/preferences`, { values: { branch_name_prefix: "right" } });
    const catalog = await service.api<ProjectScopeCatalog>("POST", "/api/settings/project-scopes", {});
    const group = catalog.groups.find((entry) => entry.members.some((member) => member.project_id === one.id));
    expect(group?.members).toHaveLength(2);
    const scopeUrl = `${service.page}#/settings/worktrees?project=${encodeURIComponent(group!.key)}`;
    await page.goto(scopeUrl);
    const environment = await service.api<{ environment_label: string }>("GET", "/api/info");
    expect(environment.environment_label.trim()).not.toBe("");
    // Worktrees selects a project. Its inherited cleanup rule names the device.
    await expect(page.getByRole("button", { name: `Project scope: ${group!.label}`, exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Device scope", exact: true })).toHaveCount(0);
    const cleanup = page.getByRole("button", { name: "Automatic worktree cleanup", exact: true, expanded: false });
    await cleanup.click();
    await expect(page.getByText(`from ${environment.environment_label}`, { exact: true })).toBeVisible();
    await page.getByRole("button", { name: "Automatic worktree cleanup", exact: true, expanded: true }).click();
    type Preference = { key: string; value: unknown; source: string };
    const pref = async (id: string, key: string) => (await service.api<Preference[]>("GET", `/api/preferences?project_id=${id}`)).find((entry) => entry.key === key);
    await page.getByRole("combobox", { name: "Search settings" }).fill("Branch prefix");
    await page.getByRole("option", { name: "Branch prefix · Git & Pull Requests", exact: true }).click();
    expect(page.url()).toContain(`project=${encodeURIComponent(group!.key)}`);
    const prefix = page.getByRole("textbox", { name: "Branch prefix", exact: true });
    await expect(prefix).toHaveAttribute("placeholder", "Mixed");
    await prefix.focus(); await prefix.press("Tab");
    expect((await pref(one.id, "branch_name_prefix"))?.value).toBe("left");
    expect((await pref(two.id, "branch_name_prefix"))?.value).toBe("right");
    await page.screenshot({ path: info.outputPath("mixed-project-settings.png") });
    await prefix.fill("shared"); await prefix.press("Tab");
    await expect.poll(async () => (await pref(two.id, "branch_name_prefix"))?.value).toBe("shared");
    await page.goto(`${scopeUrl}&checkout=${encodeURIComponent(one.id)}`);
    await expect(page.getByRole("button", { name: "Project scope: scope-one", exact: true })).toBeVisible();
    await page.getByRole("button", { name: "Project scope: scope-one", exact: true }).click();
    await expect(page.getByRole("menuitemradio", { name: group!.label, exact: true })).toHaveAttribute("aria-checked", "false");
    await expect(page.getByRole("menuitemradio", { name: "All projects", exact: true })).toHaveAttribute("aria-checked", "false");
    await page.keyboard.press("Escape");
    await page.getByRole("combobox", { name: "Search settings" }).fill("Branch prefix");
    await page.getByRole("option", { name: "Branch prefix · Git & Pull Requests", exact: true }).click();
    await expect(prefix).toHaveValue("shared");
    await prefix.fill("one-only"); await prefix.press("Tab");
    await expect.poll(async () => (await pref(one.id, "branch_name_prefix"))?.value).toBe("one-only");
    expect((await pref(two.id, "branch_name_prefix"))?.value).toBe("shared");
    // Read the body in the route, not in a waitForResponse predicate: the navigation that
    // triggers the query can evict the response body before the predicate can parse it.
    const preferenceQuery = "**/api/settings/preferences/query";
    let branchResult: ScopedPreferencesResult | undefined;
    const captureBranchPreferences = async (route: Route) => {
      const request = route.request();
      const query = request.postDataJSON() as ScopedPreferencesQuery;
      if (request.method() !== "POST" || query.scope.selection !== undefined || !query.keys?.includes("branch_name_prefix")) {
        await route.continue();
        return;
      }
      const response = await route.fetch();
      const body = await response.text();
      if (response.ok()) branchResult = JSON.parse(body) as ScopedPreferencesResult;
      await route.fulfill({ response, body });
    };
    await page.route(preferenceQuery, captureBranchPreferences);
    await page.goto(`${service.page}#/settings/worktrees`);
    await expect.poll(() => branchResult?.catalog.selection.kind, { timeout: 10_000 }).toBe("all_projects");
    await page.unroute(preferenceQuery, captureBranchPreferences);
    const branch = branchResult!.rows.find((entry) => entry.key === "branch_name_prefix");
    expect([one.id, two.id].every((id) => branch?.overrides.some((entry) => entry.project_id === id))).toBe(true);
    const row = page.locator("#source-control-branch-prefix");
    await row.getByRole("button", { name: "Default", exact: true }).click();
    await expect(row.getByText("Overridden by", { exact: true })).toBeVisible();
    await row.getByRole("button", { name: "Reset all", exact: true }).click();
    await expect.poll(async () => (await pref(one.id, "branch_name_prefix"))?.source).toBe("default");
    expect((await pref(two.id, "branch_name_prefix"))?.source).toBe("default");
    await page.goto(`${service.page}#/settings/worktrees?project=removed-project`);
    await expect(page.getByRole("button", { name: "Project scope: Unavailable project", exact: true })).toBeVisible();
    await expect(page.getByRole("textbox", { name: "Branch prefix", exact: true })).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("unavailable-project-settings.png") });
  } finally { await service.stop(); }
});
