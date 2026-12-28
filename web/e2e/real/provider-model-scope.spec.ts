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

test("Harness model preferences survive a Crew override and a rejected image keeps the draft", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    const id = "vendor/chat:1";
    const model = "local:" + id;
    const profiles = "/api/harness/profiles";
    await service.api("POST", profiles, {
      profile_id: "local", name: "Fixture local", model_id: id, allowed_models: [id],
      endpoint_url: service.url + "/v1", protocol: "open_ai_chat_completions",
      url_mode: "base_url", auth_mode: "none_local_trusted", explicit_local_trust: true,
    });
    await page.goto(service.page + "#/settings/harness");
    await page.getByRole("button", { name: "Edit Fixture local", exact: true }).click();
    await page.getByText("Model details", { exact: true }).click();
    const levels = page.getByRole("group", { name: "Effort levels" });
    for (const name of ["Low", "High"]) await levels.getByRole("checkbox", { name, exact: true }).check();
    await page.getByRole("button", { name: "Preferred effort" }).click();
    await page.getByRole("option", { name: "Low", exact: true }).click();
    await page.getByLabel("Context window", { exact: true }).fill("8192");
    const save = page.waitForResponse((r) => r.request().method() === "POST" && new URL(r.url()).pathname === profiles);
    await page.getByRole("button", { name: "Save changes", exact: true }).click();
    expect((await save).ok()).toBe(true);
    const saved = { model_settings: { [id]: { preferred_effort: "low", overrides: { context_window: 8192 } } } };
    expect(await service.api("GET", profiles)).toMatchObject({ profiles: [saved] });

    await page.goto(service.page + "#/settings/crew");
    const trigger = page.getByRole("button", { name: /^Model for Builder:/ });
    await trigger.click();
    const group = page.getByRole("dialog", { name: "Model for Builder" }).getByRole("group", { name: "Orbyn Harness" });
    await group.getByRole("option").filter({ hasText: id }).click();
    await expect(trigger).toHaveAttribute("data-model", model);
    const effort = page.getByRole("button", { name: "Effort for Builder" });
    await effort.click();
    const write = page.waitForResponse((r) => {
      if (r.request().method() !== "PUT" || !new URL(r.url()).pathname.endsWith("/selection")) return false;
      const { selection } = r.request().postDataJSON();
      return selection?.model === model && selection.effort?.id === "high";
    });
    await page.getByRole("option", { name: "High", exact: true }).click();
    const reply = await write;
    expect(reply.ok()).toBe(true);
    expect(await service.api("GET", new URL(reply.url()).pathname)).toMatchObject({
      resolved: { provider: "orbyn-harness", model, effort: "high" },
    });
    await page.reload();
    await expect(trigger).toHaveAttribute("data-model", model);
    await expect(effort).toHaveText(/High/);
    expect(await service.api("GET", profiles)).toMatchObject({ profiles: [saved] });

    const thread = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId, engine: "orbyn-harness", model, title: "Image test", worktree: null, skill_profile: null,
    });
    await page.goto(service.page + "#/threads/" + thread.id);
    const runs: string[] = [];
    page.on("request", (r) => {
      if (r.method() === "POST" && new URL(r.url()).pathname.endsWith("/runs")) runs.push(new URL(r.url()).pathname);
    });
    const draft = page.getByRole("textbox", { name: /^Message/ });
    await draft.fill("Keep my caption");
    await page.getByLabel("Attach files").first().setInputFiles({
      name: "sample.png", mimeType: "image/png",
      buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64"),
    });
    await page.getByRole("button", { name: "Send", exact: true }).click();
    await expect(page.getByText(/Choose a model that accepts images/)).toBeVisible();
    await expect(draft).toHaveValue("Keep my caption");
    await expect(page.getByRole("list", { name: "Attachments" })).toContainText("sample.png");
    expect(runs).toEqual([]);
  } finally { await service.stop(); }
});
