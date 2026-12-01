import { expect, test, type Locator, type Page, type Request, type Response } from "@playwright/test";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { desktopPerson } from "./desktop-person";
import { openExplorer, startProject, type Service } from "./service";

/**
 * The explorer's file operations against a real orbynd and a real Git checkout. The desktop
 * bridge supplies this launch's person key, so the sidebar offers New, F2 and Delete.
 * Covers: New file, New folder, a file rename and the occupied-name refusal, a file's delete
 * confirm, and a non-empty folder refused without a mutate request before an empty folder is
 * deleted. Each mutate is asserted through page.waitForResponse on
 * POST /api/threads/{id}/files/mutate (the route answers 204 on success and 400 on the refusal)
 * and on disk. Tests run serially and share the checkout: the first test's file is the occupied
 * name in the rename refusal. Not covered: another checkout or repository, other refusals, and
 * the tab a created file opens as.
 */
test.describe.configure({ mode: "serial" });

let service: Service;
let threadId = "";
let personKey = "";

const treeOf = (page: Page) => page.getByRole("tree", { name: "Projects, worktrees and files" });
const quoted = (name: string) => name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const named = (name: string) => new RegExp(`^${quoted(name)}`);
const projectPath = (...parts: string[]) => join(service.repo, ...parts);
const mutatePath = () => `/api/threads/${threadId}/files/mutate`;

function waitForMutate(page: Page): Promise<Response> {
  return page.waitForResponse(
    (response) => response.request().method() === "POST" && new URL(response.url()).pathname === mutatePath(),
  );
}

/** Sends one action from the UI and reads back its body, person key and response. */
async function sendMutate(page: Page, action: unknown, trigger: () => Promise<void>): Promise<Response> {
  const answer = waitForMutate(page);
  await trigger();
  const response = await answer;
  expect(response.request().postDataJSON()).toEqual(action);
  expect((await response.request().allHeaders())["x-orbyn-person"]).toBe(personKey);
  return response;
}

/** Opens the sidebar's New menu and returns the name field of the chosen create row. */
async function beginCreate(page: Page, item: "New file" | "New folder"): Promise<Locator> {
  const sidebar = page.getByRole("navigation", { name: "Workspace" });
  await sidebar.getByRole("button", { name: "New", exact: true }).click();
  await page.getByRole("menu", { name: "New", exact: true }).getByRole("menuitem", { name: item, exact: true }).click();
  const field = treeOf(page).getByRole("textbox", {
    name: item === "New file" ? "New file name" : "New folder name",
    exact: true,
  });
  await expect(field).toBeVisible();
  return field;
}

test.beforeAll(async () => {
  const started = await startProject({ fakeEngines: true, parentStdin: true });
  service = started.service;
  personKey = service.personKey ?? "";
  if (!personKey) throw new Error("The desktop fixture did not receive a person key.");

  // Seeded before the page opens. A thread with no worktree runs in the project folder itself.
  writeFileSync(projectPath("README.md"), "# Explorer file operations\n");
  mkdirSync(projectPath("docs"));
  writeFileSync(projectPath("docs", "one.md"), "first\n");
  writeFileSync(projectPath("docs", "two.md"), "second\n");
  mkdirSync(projectPath("empty-dir"));

  const made = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id ?? "codex",
    title: "Explorer file ops",
    model: null,
    worktree: null,
    skill_profile: null,
  });
  threadId = made.id;
});
test.afterAll(() => service.stop());

test.beforeEach(async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1400, height: 900 });
  await desktopPerson(page, personKey);
  await page.goto(`${service.page}#/threads/${threadId}`);
  const tree = await openExplorer(page);
  await expect(tree.getByRole("treeitem", { name: "docs", exact: true })).toBeVisible();
});

test("New file creates the file on disk and shows its row", async ({ page }) => {
  const tree = treeOf(page);
  const field = await beginCreate(page, "New file");
  await field.fill("notes.txt");
  const response = await sendMutate(page, { action: "create_file", path: "notes.txt" }, () => field.press("Enter"));

  expect(response.status()).toBe(204);
  expect(existsSync(projectPath("notes.txt"))).toBe(true);
  expect(readFileSync(projectPath("notes.txt"), "utf8")).toBe("");
  await expect(tree.getByRole("treeitem", { name: named("notes.txt") })).toBeVisible();
});

test("New folder creates the folder on disk and shows it empty", async ({ page }) => {
  const tree = treeOf(page);
  const field = await beginCreate(page, "New folder");
  await field.fill("new-folder");
  const response = await sendMutate(page, { action: "create_directory", path: "new-folder" }, () => field.press("Enter"));

  expect(response.status()).toBe(204);
  expect(existsSync(projectPath("new-folder"))).toBe(true);
  const created = tree.getByRole("treeitem", { name: "new-folder", exact: true });
  await expect(created).toBeVisible();
  await expect(created).toHaveAttribute("aria-expanded", "true");
  await expect(tree.getByText("This folder is empty.", { exact: true })).toBeVisible();
});

test("F2 renames a file and refuses a name already on disk", async ({ page }) => {
  const tree = treeOf(page);
  const readme = tree.getByRole("treeitem", { name: named("README.md") });
  await readme.focus();
  await page.keyboard.press("F2");
  const field = tree.getByRole("textbox", { name: "Rename README.md", exact: true });
  await expect(field).toBeVisible();
  await field.fill("guide.md");
  const renamed = await sendMutate(
    page,
    { action: "move", path: "README.md", destination: "guide.md" },
    () => field.press("Enter"),
  );

  expect(renamed.status()).toBe(204);
  expect(existsSync(projectPath("README.md"))).toBe(false);
  expect(existsSync(projectPath("guide.md"))).toBe(true);
  expect(readFileSync(projectPath("guide.md"), "utf8")).toBe("# Explorer file operations\n");
  await expect(tree.getByRole("treeitem", { name: named("guide.md") })).toBeVisible();

  // The created file from the first test is the occupied name this rename must be refused.
  const guide = tree.getByRole("treeitem", { name: named("guide.md") });
  await guide.focus();
  await page.keyboard.press("F2");
  const occupied = tree.getByRole("textbox", { name: "Rename guide.md", exact: true });
  await expect(occupied).toBeVisible();
  await occupied.fill("notes.txt");
  const refused = await sendMutate(
    page,
    { action: "move", path: "guide.md", destination: "notes.txt" },
    () => occupied.press("Enter"),
  );

  expect(refused.status()).toBe(400);
  expect(await refused.json()).toMatchObject({ code: "invalid_input", message: "The destination already exists." });
  const fieldBox = occupied.locator("xpath=..");
  await expect(fieldBox.getByRole("alert")).toHaveText("The destination already exists.");
  await expect(occupied).toBeVisible();
  await expect(occupied).toHaveAttribute("aria-invalid", "true");
  expect(existsSync(projectPath("guide.md"))).toBe(true);
  expect(existsSync(projectPath("notes.txt"))).toBe(true);
  expect(readFileSync(projectPath("guide.md"), "utf8")).toBe("# Explorer file operations\n");
  expect(readFileSync(projectPath("notes.txt"), "utf8")).toBe("");
});

test("Delete confirms with its sentence and removes the file from disk", async ({ page }) => {
  const tree = treeOf(page);
  const guide = tree.getByRole("treeitem", { name: named("guide.md") });
  await guide.click({ button: "right" });
  await page.getByRole("menu", { name: "File actions", exact: true }).getByRole("menuitem", { name: "Delete…", exact: true }).click();

  const dialog = page.getByRole("dialog", { name: "Delete guide.md?", exact: true });
  await expect(dialog).toBeVisible();
  await expect(
    dialog.getByText("It is removed from disk, not moved to the Trash. This can’t be undone.", { exact: true }),
  ).toBeVisible();
  const response = await sendMutate(
    page,
    { action: "delete", path: "guide.md" },
    () => dialog.getByRole("button", { name: "Delete guide.md", exact: true }).click(),
  );

  expect(response.status()).toBe(204);
  expect(existsSync(projectPath("guide.md"))).toBe(false);
  await expect(tree.getByRole("treeitem", { name: named("guide.md") })).toHaveCount(0);
});

test("a non-empty folder sends no mutate, and an empty folder deletes", async ({ page }) => {
  const tree = treeOf(page);
  const sent: string[] = [];
  const record = (request: Request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === mutatePath()) sent.push(request.url());
  };
  page.on("request", record);
  try {
    const docs = tree.getByRole("treeitem", { name: "docs", exact: true });
    await docs.click({ button: "right" });
    await page.getByRole("menu", { name: "Folder actions", exact: true }).getByRole("menuitem", { name: "Delete…", exact: true }).click();
    const refused = page.getByRole("dialog", { name: "docs can’t be deleted", exact: true });
    await expect(refused).toBeVisible();
    await expect(
      refused.getByText("It holds 2 items. Only empty folders can be deleted.", { exact: true }),
    ).toBeVisible();
    await expect(refused.getByRole("button", { name: "OK", exact: true })).toBeVisible();
    expect(sent).toHaveLength(0);
    expect(existsSync(projectPath("docs"))).toBe(true);
    expect(readFileSync(projectPath("docs", "one.md"), "utf8")).toBe("first\n");
    expect(readFileSync(projectPath("docs", "two.md"), "utf8")).toBe("second\n");
    await refused.getByRole("button", { name: "OK", exact: true }).click();

    const empty = tree.getByRole("treeitem", { name: "empty-dir", exact: true });
    await empty.click({ button: "right" });
    await page.getByRole("menu", { name: "Folder actions", exact: true }).getByRole("menuitem", { name: "Delete…", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Delete empty-dir?", exact: true });
    await expect(dialog).toBeVisible();
    await expect(
      dialog.getByText("It is removed from disk, not moved to the Trash. This can’t be undone.", { exact: true }),
    ).toBeVisible();
    const response = await sendMutate(
      page,
      { action: "delete", path: "empty-dir" },
      () => dialog.getByRole("button", { name: "Delete empty-dir", exact: true }).click(),
    );

    expect(response.status()).toBe(204);
    expect(existsSync(projectPath("empty-dir"))).toBe(false);
    await expect(tree.getByRole("treeitem", { name: "empty-dir", exact: true })).toHaveCount(0);
    expect(sent).toHaveLength(1);
  } finally {
    page.off("request", record);
  }
});
