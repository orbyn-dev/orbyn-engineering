import { selectNative } from "../support/nativeSelect";
import { expect, test, type Page } from "@playwright/test";
import { readFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { execFileSync } from "node:child_process";
import type { EngineModels, EngineStatus } from "../../src/api/types";
import type { ProjectScopeCatalog } from "../../src/generated/ProjectScopeCatalog";
import { projectSettingsUrl, startProject, settled, type Service } from "./service";

const defaults = (page: Page) => page.getByRole("region", { name: "Model defaults", exact: true });
const modelRow = (page: Page) => defaults(page).locator(".setting-line").filter({
  has: page.locator(".setting-line-title").filter({ hasText: /^Default model$/ }),
});
const values = async (service: Service, project?: string) => Object.fromEntries(
  (await service.api<{ key: string; value: unknown }[]>("GET", project ? `/api/preferences?project_id=${project}` : "/api/preferences"))
    .filter((row) => row.key === "default_engine" || row.key === "default_model").map((row) => [row.key, row.value]),
);
async function selectModel(page: Page, label: string, provider = "Codex") {
  await modelRow(page).locator("[data-model-trigger]").click();
  const picker = page.getByRole("dialog", { name: "Choose a model" });
  await picker.getByRole("toolbar", { name: "Provider" }).getByRole("button", { name: provider, exact: true }).click();
  await picker.getByRole("option").filter({ has: page.getByText(label, { exact: true }) }).click();
}

test("a scoped model pick commits the tuple, preserves environment defaults and reaches a new draft thread", async ({ page }, info) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    const catalog = await service.api<EngineModels>("GET", "/api/engines/codex/models");
    const model = catalog.models.find((entry) => entry.id === "fake-small")!;
    expect(model).toBeTruthy();
    await service.api("PUT", "/api/preferences", { values: { default_engine: "codex", default_model: "fake-model" } });
    const before = await values(service);
    const originalReadme = readFileSync(join(service.repo, "README.md"), "utf8");
    await page.goto(await projectSettingsUrl(service, projectId, "providers"));
    await expect(modelRow(page)).toBeVisible();
    const saved = page.waitForResponse((response) => response.request().method() === "PUT"
      && new URL(response.url()).pathname === "/api/settings/preferences");
    await selectModel(page, model.label);
    const response = await saved;
    expect(response.ok()).toBe(true);
    expect(response.request().postDataJSON().edits).toEqual({
      default_engine: { op: "set", value: "codex" }, default_model: { op: "set", value: "fake-small" },
      default_effort: { op: "set", value: "" }, default_model_options: { op: "set", value: {} },
    });
    await expect.poll(() => values(service, projectId)).toEqual({ default_engine: "codex", default_model: "fake-small" });
    expect(await values(service)).toEqual(before);
    expect(readFileSync(join(service.repo, "README.md"), "utf8")).toBe(originalReadme);
    expect(existsSync(join(service.repo, "orbyn.json"))).toBe(false);
    await page.screenshot({ path: info.outputPath("project-model.png") });
    await page.goto(`${service.page}#/new/${projectId}`);
    const box = page.getByRole("textbox", { name: /^Message/ });
    await expect(page.locator("[data-model-trigger]")).toHaveAccessibleName(model.label);
    await box.fill("model defaults fixture");
    const created = page.waitForResponse((reply) => reply.request().method() === "POST" && new URL(reply.url()).pathname === "/api/threads");
    await page.getByRole("button", { name: "Send", exact: true }).click();
    const thread = await (await created).json() as { id: string; engine: string; model: string };
    expect(thread.engine).toBe("codex"); expect(thread.model).toBe("fake-small");
    await settled(service, thread.id);
  } finally { await service.stop(); }
});

test("a real version conflict retains the model choice until explicit reload and retry", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    const catalog = await service.api<EngineModels>("GET", "/api/engines/codex/models");
    const model = catalog.models.find((entry) => entry.id === "fake-small")!;
    await page.goto(await projectSettingsUrl(service, projectId, "providers"));
    await expect(modelRow(page).locator("[data-model-trigger]")).toBeEnabled();
    await service.api("PUT", `/api/projects/${projectId}/preferences`, { values: { default_engine: "codex", default_model: "external-choice" } });
    await selectModel(page, model.label);
    const conflict = defaults(page).getByRole("alert").filter({ has: page.getByRole("button", { name: "Reload", exact: true }) });
    await expect(conflict).toBeVisible();
    expect(await values(service, projectId)).toEqual({ default_engine: "codex", default_model: "external-choice" });
    const retry = defaults(page).getByRole("button", { name: "Retry", exact: true });
    await expect(retry).toBeDisabled();
    await conflict.getByRole("button", { name: "Reload", exact: true }).click();
    await expect(retry).toBeEnabled();
    expect(await values(service, projectId)).toEqual({ default_engine: "codex", default_model: "external-choice" });
    await retry.click();
    await expect.poll(() => values(service, projectId)).toEqual({ default_engine: "codex", default_model: model.id });
  } finally { await service.stop(); }
});

test("Inherit and environment Reset all preserve defaults and remove only project model overrides", async ({ page }, info) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    await service.api("PUT", "/api/preferences", { values: { default_engine: "codex", default_model: "fake-model" } });
    await service.api("PUT", `/api/projects/${projectId}/preferences`, { values: { default_engine: "codex", default_model: "fake-small" } });
    await page.goto(await projectSettingsUrl(service, projectId, "providers"));
    await modelRow(page).getByRole("button", { name: "Inherit", exact: true }).click();
    await page.getByRole("dialog", { name: "Reset model defaults?" }).getByRole("button", { name: "Reset model defaults" }).click();
    await expect.poll(() => values(service, projectId)).toEqual(await values(service));
    await service.api("PUT", `/api/projects/${projectId}/preferences`, { values: { default_engine: "codex", default_model: "fake-small" } });
    await page.goto(`${service.page}#/settings/providers`);
    await expect(modelRow(page).locator("[data-model-trigger]")).toHaveAccessibleName("fake-model");
    await modelRow(page).getByRole("button", { name: "Reset all", exact: true }).click();
    await page.getByRole("dialog", { name: "Reset model defaults?" }).getByRole("button", { name: "Reset model defaults" }).click();
    await expect.poll(() => values(service, projectId)).toEqual({ default_engine: "codex", default_model: "fake-model" });
    expect(await values(service)).toEqual({ default_engine: "codex", default_model: "fake-model" });
    await page.setViewportSize({ width: 600, height: 850 });
    await expect(modelRow(page)).toBeVisible();
    await page.screenshot({ path: info.outputPath("environment-model-narrow.png") });
  } finally { await service.stop(); }
});

test("a Mixed project group changes both captured checkouts while a checkout choice stays isolated", async ({ page }, info) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    const peer = await service.api<{ id: string; path: string }>("POST", "/api/projects/create", { name: "model-peer", readme: true });
    for (const path of [service.repo, peer.path]) execFileSync("git", ["-C", path, "config", "--local", "remote.origin.url", "https://fixture.invalid/Owner/Models.git"]);
    await service.api("PUT", `/api/projects/${projectId}/preferences`, { values: { default_engine: "codex", default_model: "fake-small" } });
    await service.api("PUT", `/api/projects/${peer.id}/preferences`, { values: { default_engine: "codex", default_model: "fake-model" } });
    const scopes = await service.api<ProjectScopeCatalog>("POST", "/api/settings/project-scopes", {});
    const group = scopes.groups.find((entry) => entry.members.some((member) => member.project_id === projectId))!;
    expect(group.members).toHaveLength(2);
    const catalog = await service.api<EngineModels>("GET", "/api/engines/codex/models");
    const small = catalog.models.find((entry) => entry.id === "fake-small")!;
    await page.goto(`${service.page}#/settings/providers?project=${encodeURIComponent(group.key)}`);
    await expect(modelRow(page).locator("[data-model-trigger]")).toHaveAccessibleName("Mixed");
    await page.screenshot({ path: info.outputPath("mixed-model-group.png") });
    expect((await values(service, peer.id)).default_model).toBe("fake-model");
    await selectModel(page, small.label);
    await expect.poll(() => values(service, peer.id)).toEqual({ default_engine: "codex", default_model: "fake-small" });
    expect(await values(service, projectId)).toEqual({ default_engine: "codex", default_model: "fake-small" });
    await page.goto(await projectSettingsUrl(service, peer.id, "providers"));
    await modelRow(page).getByRole("button", { name: "Automatic", exact: true }).click();
    await expect.poll(() => values(service, peer.id)).toEqual({ default_engine: "", default_model: "" });
    expect(await values(service, projectId)).toEqual({ default_engine: "codex", default_model: "fake-small" });
  } finally { await service.stop(); }
});

test("Escape closes only the model picker inside the settings page, including from its provider rail", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    for (const focus of ["search", "provider"]) {
      await page.goto(await projectSettingsUrl(service, projectId, "providers"));
      const settings = page.getByRole("region", { name: "Settings", exact: true });
      await expect(settings).toBeVisible();
      const trigger = modelRow(page).locator("[data-model-trigger]");
      await trigger.click();
      const picker = page.getByRole("dialog", { name: "Choose a model" });
      await expect(picker).toBeVisible();
      const search = picker.getByRole("combobox", { name: "Search models" });
      await expect(search).toBeFocused();
      if (focus === "provider") {
        await search.press("Tab");
        await expect(picker.getByRole("toolbar", { name: "Provider" }).getByRole("button", { pressed: true })).toBeFocused();
      }
      await page.keyboard.press("Escape");
      await expect(picker).toHaveCount(0);
      await expect(settings).toBeVisible();
      await expect(trigger).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(settings).toHaveCount(0);
    }
  } finally { await service.stop(); }
});

const prefs = async (service: Service, project?: string) => Object.fromEntries(
  (await service.api<{ key: string; value: unknown }[]>("GET", project ? `/api/preferences?project_id=${project}` : "/api/preferences"))
    .map((row) => [row.key, row.value]));

test("default effort, options and fallback save for the project and reach a new thread", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    const catalog = await service.api<EngineModels>("GET", "/api/engines/codex/models");
    const tuned = catalog.models.find((entry) => entry.options.some((option) => option.id === "effort" && option.values.length > 1))!;
    const effort = tuned.options.find((option) => option.id === "effort")!;
    const tier = tuned.options.find((option) => option.id === "service_tier")!;
    expect(tier).toBeTruthy();
    const deep = effort.values.find((value) => !value.default)!;
    const before = await prefs(service);
    await page.goto(await projectSettingsUrl(service, projectId, "providers"));
    await expect(modelRow(page)).toBeVisible();
    const put = () => page.waitForResponse((response) => response.request().method() === "PUT"
      && new URL(response.url()).pathname === "/api/settings/preferences");
    let saved = put();
    await selectModel(page, tuned.label);
    expect((await saved).ok()).toBe(true);

    // Effort and options save with the model as one tuple.
    const effortSelect = page.getByRole("button", { name: `Default ${effort.label}` });
    await expect(effortSelect).toBeEnabled();
    saved = put();
    await selectNative(page, `Default ${effort.label}`, `${effort.label}: ${deep.label}`);
    expect((await saved).request().postDataJSON().edits).toEqual({
      default_engine: { op: "set", value: "codex" }, default_model: { op: "set", value: tuned.id },
      default_effort: { op: "set", value: deep.id }, default_model_options: { op: "set", value: {} },
    });
    const tierSelect = page.getByRole("button", { name: `Default ${tier.label}` });
    await expect(tierSelect).toBeEnabled();
    saved = put();
    await selectNative(page, `Default ${tier.label}`, `${tier.label}: ${tier.values[0]!.label}`);
    expect((await saved).ok()).toBe(true);
    await expect.poll(async () => {
      const project = await prefs(service, projectId);
      return [project.default_model, project.default_effort, project.default_model_options];
    }).toEqual([tuned.id, deep.id, { service_tier: tier.values[0]!.id }]);

    // The fallback model is the project's own; the environment keeps none.
    await selectNative(page, "Fallback model", "Other…");
    const fallback = page.getByRole("textbox", { name: "Model id" });
    saved = put();
    await fallback.fill(" fake-small ");
    await fallback.blur();
    expect((await saved).ok()).toBe(true);
    await expect.poll(async () => (await prefs(service, projectId)).fallback_model).toBe("fake-small");
    const after = await prefs(service);
    for (const key of ["default_engine", "default_model", "default_effort", "default_model_options", "fallback_model"]) {
      expect(after[key]).toEqual(before[key]);
    }

    // Choosing another model clears the effort and options that belonged to the first.
    saved = put();
    await selectModel(page, catalog.models.find((entry) => entry.id === "fake-small")!.label);
    expect((await saved).request().postDataJSON().edits.default_effort).toEqual({ op: "set", value: "" });
    saved = put();
    await selectModel(page, tuned.label);
    await saved;
    saved = put();
    await selectNative(page, `Default ${effort.label}`, `${effort.label}: ${deep.label}`);
    await saved;

    await page.goto(`${service.page}#/new/${projectId}`);
    await page.getByRole("textbox", { name: /^Message/ }).fill("tuned defaults fixture");
    const created = page.waitForResponse((reply) => reply.request().method() === "POST" && new URL(reply.url()).pathname === "/api/threads");
    await page.getByRole("button", { name: "Send", exact: true }).click();
    const thread = await (await created).json() as { id: string; model: string; effort?: string };
    expect(thread.model).toBe(tuned.id);
    expect(thread.effort).toBe(deep.id);
    await settled(service, thread.id);
  } finally { await service.stop(); }
});

test("a provider pick saves a different engine and the Unmanaged default carries its reason until the provider changes", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    // Kiro is a known ACP engine whose launch cannot ask before it acts. Adding it as a
    // provider runs the real service's known-engine rule against the protocol double.
    const kiro = await service.api<EngineStatus>("POST", "/api/engines/custom", {
      id: "kiro", name: "Kiro", tier: "acp", target: service.fakeEngine, args: ["acp"],
    });
    expect(kiro.capabilities.managed).toBe(false);
    expect(kiro.installed).toBe(true);
    const kiroModels = await service.api<EngineModels>("GET", "/api/engines/kiro/models");
    const kiroModel = kiroModels.models.find((entry) => entry.id === "acp-small")!;
    expect(kiroModel).toBeTruthy();
    const codexModel = (await service.api<EngineModels>("GET", "/api/engines/codex/models"))
      .models.find((entry) => entry.id === "fake-small")!;
    expect(codexModel).toBeTruthy();
    const before = await values(service);

    await page.goto(await projectSettingsUrl(service, projectId, "providers"));
    await expect(modelRow(page)).toBeVisible();
    await expect(modelRow(page).locator("[data-model-trigger]")).toHaveAccessibleName("Automatic");
    await expect(modelRow(page).getByText("Unmanaged", { exact: true })).toHaveCount(0);

    // The picker's provider rail changes the default's engine and model together.
    const put = () => page.waitForResponse((response) => response.request().method() === "PUT"
      && new URL(response.url()).pathname === "/api/settings/preferences");
    let saved = put();
    await selectModel(page, kiroModel.label, "Kiro (Unmanaged)");
    const providerSave = await saved;
    expect(providerSave.ok()).toBe(true);
    expect(providerSave.request().postDataJSON().edits).toEqual({
      default_engine: { op: "set", value: "kiro" }, default_model: { op: "set", value: kiroModel.id },
      default_effort: { op: "set", value: "" }, default_model_options: { op: "set", value: {} },
    });
    await expect.poll(() => values(service, projectId)).toEqual({ default_engine: "kiro", default_model: kiroModel.id });
    await expect(modelRow(page).locator("[data-model-trigger]")).toHaveAccessibleName(kiroModel.label);

    // The default engine's words and the reason the service reported for it.
    const unmanaged = modelRow(page).getByText("Unmanaged", { exact: true });
    await expect(unmanaged).toBeVisible();
    await expect(unmanaged).toHaveAttribute("title", "Orbyn cannot ask before Kiro acts.");
    await expect(modelRow(page).getByText("Not verified", { exact: true })).toBeVisible();
    await expect(defaults(page).getByText("Orbyn cannot ask before Kiro acts. New threads on it carry no access control.")).toBeVisible();

    // Changing the provider to a managed engine removes the words.
    saved = put();
    await selectModel(page, codexModel.label);
    const managedSave = await saved;
    expect(managedSave.ok()).toBe(true);
    expect(managedSave.request().postDataJSON().edits).toMatchObject({
      default_engine: { op: "set", value: "codex" }, default_model: { op: "set", value: codexModel.id },
    });
    await expect.poll(() => values(service, projectId)).toEqual({ default_engine: "codex", default_model: codexModel.id });
    await expect(modelRow(page).locator("[data-model-trigger]")).toHaveAccessibleName(codexModel.label);
    await expect(modelRow(page).getByText("Unmanaged", { exact: true })).toHaveCount(0);
    await expect(modelRow(page).getByText("Not verified", { exact: true })).toHaveCount(0);
    await expect(defaults(page).getByText(/carry no access control/)).toHaveCount(0);
    expect(await values(service)).toEqual(before);
  } finally { await service.stop(); }
});
