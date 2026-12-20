import { expect, test } from "@playwright/test";
import { startProject } from "./service";

const initial = [
  { engine: "codex", id: "initial-choice", label: "Initial choice", forward: { keep: true } },
  { engine: "claude", id: "other-engine", label: "Other engine" },
];

test("custom model edits retain their environment target and a conflicting draft", async ({ page }, info) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    await service.api("PUT", "/api/preferences", { values: { custom_models: initial } });
    const catalog = await service.api<{ groups: { key: string; members: { project_id: string }[] }[] }>("POST", "/api/settings/project-scopes", {});
    const group = catalog.groups.find((entry) => entry.members.some((member) => member.project_id === projectId))!;
    await page.goto(`${service.page}#/settings/providers?project=${encodeURIComponent(group.key)}`);
    await page.getByRole("table", { name: "Providers" }).getByRole("button", { name: "Open Codex", exact: true }).click();
    await page.getByRole("tab", { name: "Models", exact: true }).click();
    const row = page.getByRole("tabpanel", { name: "Models", exact: true });
    await expect(row.getByRole("button", { name: "Remove Initial choice", exact: true })).toBeVisible();
    const input = row.getByLabel("Model ID", { exact: true });
    const add = row.getByRole("button", { name: "Add custom model ID", exact: true });
    await input.fill("draft-choice");
    // Wait for the original preferences revision before introducing the competing write.
    await expect(add).toBeEnabled();
    const external = { engine: "codex", id: "external-choice", label: "External choice", forward: "preserve" };
    const externalValues = [...initial, external, null, { unknown_format: ["preserve"] }];
    await service.api("PUT", "/api/preferences", { values: { custom_models: externalValues } });
    const models = async () => (await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences"))
      .find((entry) => entry.key === "custom_models")!.value;
    const conflict = page.waitForResponse((response) =>
      response.request().method() === "PUT" && new URL(response.url()).pathname === "/api/settings/preferences",
    );
    await add.click();
    expect((await conflict).status()).toBe(409);
    await expect.poll(models).toEqual(externalValues);
    await expect(row.getByRole("alert")).toBeVisible();
    await expect(input).toHaveValue("draft-choice");
    await expect(add).toBeEnabled();
    await add.click();
    await expect.poll(models).toEqual([...externalValues, { engine: "codex", id: "draft-choice", label: "draft-choice" }]);
    await expect(input).toHaveValue("");
    const project = await service.api<{ key: string; source: string }[]>("GET", `/api/preferences?project_id=${projectId}`);
    expect(project.find((entry) => entry.key === "custom_models")?.source).toBe("global");
    await page.screenshot({ path: info.outputPath("custom-model-environment.png") });
  } finally { await service.stop(); }
});

test("an unavailable project selection cannot submit a custom model edit", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    await service.api("PUT", "/api/preferences", { values: { custom_models: initial } });
    const catalog = await service.api<{ groups: { key: string; members: { project_id: string }[] }[] }>("POST", "/api/settings/project-scopes", {});
    const group = catalog.groups.find((entry) => entry.members.some((member) => member.project_id === projectId))!;
    await service.api("DELETE", `/api/projects/${projectId}`);
    await page.goto(`${service.page}#/settings/providers?project=${encodeURIComponent(group.key)}`);
    await page.getByRole("table", { name: "Providers" }).getByRole("button", { name: "Open Codex", exact: true }).click();
    await page.getByRole("tab", { name: "Models", exact: true }).click();
    const row = page.getByRole("tabpanel", { name: "Models", exact: true });
    await expect(page.getByRole("status").filter({ hasText: "This selection is no longer available" })).toBeVisible();
    const input = row.getByLabel("Model ID", { exact: true });
    await input.fill("unavailable-choice");
    await expect(row.getByRole("button", { name: "Add custom model ID", exact: true })).toBeDisabled();
    await input.press("Enter");
    const models = (await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences")).find((entry) => entry.key === "custom_models")!.value;
    expect(models).toEqual(initial);
  } finally { await service.stop(); }
});
