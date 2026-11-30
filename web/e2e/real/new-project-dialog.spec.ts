//! F11: the New project dialog's Icon row and the private-publish choice withheld while publishing is unsupported.
import { expect, test, type Page } from "@playwright/test";
import type { Project } from "../../src/generated/Project";
import { startProject, type Service } from "./service";

let service: Service;
let projectId = "";

const palette = (page: Page) => page.getByRole("dialog", { name: "Command palette" });
const newProject = (page: Page) => page.getByRole("dialog", { name: "New project", exact: true });
const picker = (page: Page) => page.getByRole("dialog", { name: "Choose project icon", exact: true });

/** Opens the real add-project palette and its New project view from the workspace sidebar. */
async function openNewProject(page: Page) {
  await page.goto(`${service.page}#/new/scratch`);
  const sidebar = page.getByRole("navigation", { name: "Workspace", exact: true });
  await expect(sidebar).toBeVisible({ timeout: 30_000 });
  await sidebar.getByRole("button", { name: "Add project", exact: true }).click();
  await expect(palette(page)).toBeVisible();
  await palette(page).getByRole("button", { name: /New project/ }).click();
  await expect(newProject(page)).toBeVisible();
  return newProject(page);
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ multiRepo: true }));
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1440, height: 900 }));

test("the New project Icon row defaults to Automatic and writes the chosen icon after the project exists", async ({ page }) => {
  const dialog = await openNewProject(page);
  // The row itself, before the picker is opened: no choice yet.
  await expect(dialog.getByText("Icon", { exact: true })).toBeVisible();
  await expect(dialog.getByText("Automatic", { exact: true })).toBeVisible();

  const writes: string[] = [];
  page.on("request", (request) => {
    if (request.method() !== "POST") return;
    const path = new URL(request.url()).pathname;
    if (path === "/api/projects/create" || path === "/api/settings/projects/icon") writes.push(path);
  });

  // The project setting's picker, opened from this row: the same icon type, colors, icons and Save.
  await dialog.getByRole("button", { name: "Choose a project icon", exact: true }).click();
  const choosing = picker(page);
  await expect(choosing.getByRole("group", { name: "Icon type", exact: true })).toBeVisible();
  await expect(choosing.getByRole("group", { name: "Icon color", exact: true })).toBeVisible();
  await expect(choosing.getByRole("group", { name: "Icons", exact: true })).toBeVisible();
  await choosing.getByRole("searchbox", { name: "Search Lucide icons", exact: true }).fill("rocket");
  await choosing.getByRole("button", { name: "Rocket", exact: true }).click();
  await choosing.getByRole("button", { name: "Blue", exact: true }).click();
  await choosing.getByRole("button", { name: "Save icon", exact: true }).click();
  await expect(choosing).toHaveCount(0);
  await expect(dialog.locator(".add-project-icon-name")).toHaveText("Rocket");
  // Choosing an icon stages it in the dialog; nothing is written before the project exists.
  expect(writes).toEqual([]);

  await dialog.getByLabel("Name", { exact: true }).fill("icon-after-create");
  await dialog.getByRole("button", { name: "Create project", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => writes).toEqual(["/api/projects/create", "/api/settings/projects/icon"]);

  const created = (await service.api<Project[]>("GET", "/api/projects")).find((project) => project.name === "icon-after-create");
  expect(created?.project_icon).toEqual({ kind: "lucide", name: "rocket", color: "blue" });
});

test("the New project dialog withholds the private-publish checkbox while publish_repo answers 422 unsupported", async ({ page }) => {
  // The service's own publish route is the evidence that publishing is still unbuilt. Signing in to GitHub is out of
  // scope here, and the row is withheld before any account because the flow does not offer publishing yet.
  const repos = await service.api<{ repositories: { id: string; primary: boolean }[] }>("GET", `/api/projects/${projectId}/repos`);
  const primary = repos.repositories.find((row) => row.primary);
  if (!primary) throw new Error("The fixture project has no primary repository.");
  const refused = await service
    .api("POST", `/api/projects/${projectId}/repos/${primary.id}/publish`, { name: "orbyn-dev/private-publish", visibility: "private" })
    .catch((error: unknown) => String(error));
  expect(refused).toContain("422");
  expect(refused).toContain("Publishing a repository arrives in a later update.");

  const dialog = await openNewProject(page);
  await expect(dialog.getByRole("checkbox", { name: "Publish to GitHub as a private repository" })).toHaveCount(0);
  await expect(dialog.getByText(/private repository/i)).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: "Create project", exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Create and publish…", exact: true })).toHaveCount(0);
});
