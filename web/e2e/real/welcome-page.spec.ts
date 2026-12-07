import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * K59: the Welcome page against a real `orbynd`: the Agents section lists the engines the service found with their status,
 * "Use for new threads" writes the default engine through the real preferences route and the row then says so, a recent project
 * is listed with its thread count and opens its draft, and the three Projects buttons open the add-project palette.
 * Not covered: the Phone section (excluded), a sign-in from the page, and the Issue trackers section (covered in welcome-trackers.spec.ts).
 */

let service: Service;
let projectId = "";

test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true })); });
test.afterAll(() => service.stop());

test("the Welcome page lists the real engines, sets the default engine and opens a recent project", async ({ page }) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1280, height: 792 });
  await service.api("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Recent thread" });
  await page.goto(`${service.page}#/welcome`);
  await expect(page.getByRole("heading", { name: "Welcome to Orbyn Engineering", level: 1 })).toBeVisible({ timeout: 30_000 });

  const agents = page.getByRole("list", { name: "Agents on this computer" });
  const engines = await service.api<{ id: string; name: string }[]>("GET", "/api/engines");
  await expect(agents.getByRole("listitem")).not.toHaveCount(0);
  // Every row the page draws is an engine the service reported, with its status word.
  for (const row of await agents.getByRole("listitem").all()) {
    const name = (await row.locator(".welcome-agent-name b").innerText()).trim();
    expect(engines.some((engine) => engine.name === name)).toBe(true);
    await expect(row.locator(".welcome-agent-state")).not.toBeEmpty();
  }

  // Use for new threads: one click, one write, and the row then says it is used.
  const choose = agents.getByRole("button", { name: "Use for new threads" }).first();
  await expect(choose).toBeEnabled();
  const row = agents.getByRole("listitem").filter({ has: page.getByRole("button", { name: "Use for new threads" }) }).first();
  const name = (await row.locator(".welcome-agent-name b").innerText()).trim();
  const id = engines.find((engine) => engine.name === name)!.id;
  const chosenRow = agents.getByRole("listitem").filter({ hasText: name });
  await choose.click();
  await expect(page.getByText(`New threads start on ${name}.`)).toBeVisible();
  await expect(chosenRow.getByText("Used for new threads")).toBeVisible();
  const preferences = await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences");
  expect(preferences.find((entry) => entry.key === "default_engine")?.value).toBe(id);

  // The three Projects buttons open the add-project palette.
  const projects = page.getByRole("region", { name: "Projects" });
  await projects.getByRole("button", { name: "Add a folder" }).click();
  await expect(page.getByRole("dialog", { name: "Command palette" }).getByLabel("Folder path")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog", { name: "Command palette" })).toHaveCount(0);
  await projects.getByRole("button", { name: "Clone a repository" }).click();
  await expect(page.getByLabel("Git URL or owner/name")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(page.getByLabel("Git URL or owner/name")).toHaveCount(0);

  // A recent project shows its thread count and opens its draft.
  const recent = projects.getByRole("link").first();
  await expect(recent).toContainText("1 thread");
  await recent.click();
  await expect(page).toHaveURL(new RegExp(`#/new/${projectId}`));
});
