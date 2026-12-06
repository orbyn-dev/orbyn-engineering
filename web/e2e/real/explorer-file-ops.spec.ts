import { expect, test, type Locator, type Page, type Request, type Response } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { PERSON_HEADER } from "../../src/api/personKey";
import { desktopPerson } from "./desktop-person";
import { openExplorer, startProject, startService, type Service } from "./service";

/**
 * The explorer's file operations against a real orbynd and a real Git checkout. The desktop
 * bridge supplies this launch's person key, so the sidebar offers New, F2 and Delete.
 * Covers: New file, New folder, a file rename and the occupied-name refusal, a file's delete
 * confirm, and a non-empty folder refused without a mutate request before an empty folder is
 * deleted. Each mutate is asserted through page.waitForResponse on
 * POST /api/threads/{id}/files/mutate (the route answers 204 on success and 400 on the refusal)
 * and on disk. Tests run serially and share the checkout: the first test's file is the occupied
 * name in the rename refusal. Not covered by the UI tests: other refusals and the tab a created
 * file opens as.
 *
 * The explorer draws no file controls on another worktree or on an untrusted repository, so
 * those cases and the missing person key are sent straight to the service's routes and asserted
 * on the service's answer and on disk: `POST /api/threads/{id}/files/mutate` for a thread that
 * runs in a second worktree, `POST /api/threads/{id}/files/mutate` (no `repo_id` for the primary
 * repository and `?repo_id=<id>` for a secondary repository) through the Explorer UI on a
 * multi-repository thread, `POST /api/projects/{id}/worktrees/{worktree}/file-actions` for a
 * worktree addressed by id, and the same write without the person key on a service that enforces it.
 */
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

test.describe("in the thread's own checkout", () => {
  test.describe.configure({ mode: "serial" });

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
});

interface Answer {
  status: number;
  body: { code?: string; message?: string } | null;
}

/** One call to a service's route, with the launch token and, only when given, the person key. */
async function call(target: Service, method: string, path: string, body?: unknown, key?: string): Promise<Answer> {
  const token = new URL(target.page).searchParams.get("token") ?? "";
  const response = await fetch(`${target.url}${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      ...(key ? { [PERSON_HEADER]: key } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  return { status: response.status, body: text ? (JSON.parse(text) as Answer["body"]) : null };
}

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, stdio: "ignore" });

test.describe("on another worktree of the same project", () => {
  test.describe.configure({ mode: "serial", timeout: 60_000 });

  let other: Service;
  let projectId = "";
  let worktreeThread = "";
  let worktreeId = "";
  let worktreePath = "";

  test.beforeAll(async () => {
    const started = await startProject({ fakeEngines: true });
    other = started.service;
    projectId = started.projectId;
    const made = await other.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId,
      engine: started.engines[0]?.id ?? "codex",
      title: "Second worktree",
      model: null,
      worktree: "ops-wt",
      skill_profile: null,
    });
    worktreeThread = made.id;
    // The worktree is made after the thread starts: read the project's own list until it shows the linked one.
    await expect
      .poll(async () => {
        const listed = await other.api<{ worktrees: { id: string; path: string; is_main: boolean }[] }>(
          "GET",
          `/api/projects/${projectId}/worktrees?refresh=1`,
        );
        const linked = listed.worktrees.find((entry) => !entry.is_main);
        worktreeId = linked?.id ?? "";
        worktreePath = linked?.path ?? "";
        return worktreePath !== "" && existsSync(join(worktreePath, "README.md"));
      })
      .toBe(true);
  });
  test.afterAll(() => other.stop());

  test("a mutate addressed to the worktree's thread lands in that worktree and not in the primary checkout", async () => {
    expect(worktreePath).not.toBe(other.repo);
    const route = `/api/threads/${worktreeThread}/files/mutate`;

    const created = await call(other, "POST", route, { action: "create_file", path: "made-here.txt" });
    expect(created.status).toBe(204);
    expect(existsSync(join(worktreePath, "made-here.txt"))).toBe(true);
    expect(existsSync(join(other.repo, "made-here.txt"))).toBe(false);

    // README.md is in both checkouts: renaming it in the worktree leaves the primary's own copy where it was.
    const renamed = await call(other, "POST", route, { action: "move", path: "README.md", destination: "renamed.md" });
    expect(renamed.status).toBe(204);
    expect(existsSync(join(worktreePath, "README.md"))).toBe(false);
    expect(readFileSync(join(worktreePath, "renamed.md"), "utf8")).toBe("# Repo\n");
    expect(readFileSync(join(other.repo, "README.md"), "utf8")).toBe("# Repo\n");
    expect(existsSync(join(other.repo, "renamed.md"))).toBe(false);

    const deleted = await call(other, "POST", route, { action: "delete", path: "made-here.txt" });
    expect(deleted.status).toBe(204);
    expect(existsSync(join(worktreePath, "made-here.txt"))).toBe(false);
    expect(readFileSync(join(other.repo, "README.md"), "utf8")).toBe("# Repo\n");
  });

  test("a file action addressed to the worktree's id lands in that worktree and not in the primary checkout", async () => {
    const route = `/api/projects/${projectId}/worktrees/${worktreeId}/file-actions`;
    const created = await call(other, "POST", route, { action: "create_directory", path: "by-id" });
    expect(created.status).toBe(204);
    expect(existsSync(join(worktreePath, "by-id"))).toBe(true);
    expect(existsSync(join(other.repo, "by-id"))).toBe(false);
  });
});

test.describe("on a multi-repository thread", () => {
  test.describe.configure({ mode: "serial", timeout: 60_000 });

  let multi: Service;
  let multiKey = "";
  let threadOf = "";
  let secondRepoId = "";
  let primaryWorktree = "";
  let secondWorktree = "";
  let primaryName = "";
  let secondName = "";

  test.beforeAll(async () => {
    const started = await startProject({ multiRepo: true, fakeEngines: true, parentStdin: true });
    multi = started.service;
    multiKey = multi.personKey ?? "";
    if (!multiKey) throw new Error("The multi-repo fixture did not receive a person key.");
    const projectId = started.projectId;
    // The same notes.txt is in both repositories before the thread is cut, so each worktree starts with its own copy.
    writeFileSync(join(multi.repo, "notes.txt"), "primary notes\n");
    git(multi.repo, "add", "notes.txt");
    git(multi.repo, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "Notes");
    const secondRepo = join(dirname(multi.dataDir), "second-repo");
    mkdirSync(secondRepo);
    writeFileSync(join(secondRepo, "notes.txt"), "second notes\n");
    for (const args of [["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First"]]) {
      git(secondRepo, ...args);
    }
    const added = await multi.api<{ id: string }>("POST", `/api/projects/${projectId}/repos/add-folder`, { path: secondRepo });
    secondRepoId = added.id;
    await multi.api("POST", `/api/projects/${projectId}/repos/${secondRepoId}/trust`);

    const thread = await multi.api<{ id: string }>("POST", `/api/projects/${projectId}/repo-threads`, {
      repos: [{ repo_id: projectId, base_branch: "main" }, { repo_id: secondRepoId, base_branch: "main" }],
      engine: "codex",
      model: null,
      permission_mode: "supervised",
    });
    threadOf = thread.id;
    const folder = await multi.api<{ root: string; repos: { repo_id: string; name: string }[] }>("GET", `/api/threads/${threadOf}/task-folder`);
    const primary = folder.repos.find((repo) => repo.repo_id === projectId);
    const second = folder.repos.find((repo) => repo.repo_id === secondRepoId);
    if (!primary || !second) throw new Error("The task folder is missing a repository.");
    primaryName = primary.name;
    secondName = second.name;
    primaryWorktree = join(folder.root, primary.name);
    secondWorktree = join(folder.root, second.name);
    expect(readFileSync(join(primaryWorktree, "notes.txt"), "utf8")).toBe("primary notes\n");
    expect(readFileSync(join(secondWorktree, "notes.txt"), "utf8")).toBe("second notes\n");
  });
  test.afterAll(() => multi.stop());

  async function sendRepoMutate(
    page: Page,
    repoId: string | null,
    action: unknown,
    trigger: () => Promise<void>,
  ): Promise<Response> {
    const answer = page.waitForResponse(
      (response) =>
        response.request().method() === "POST" &&
        new URL(response.url()).pathname === `/api/threads/${threadOf}/files/mutate`,
    );
    await trigger();
    const response = await answer;
    expect(new URL(response.url()).searchParams.get("repo_id")).toBe(repoId);
    expect(response.request().postDataJSON()).toEqual(action);
    expect((await response.request().allHeaders())[PERSON_HEADER]).toBe(multiKey);
    return response;
  }

  test("creates, renames, and deletes in both the primary repository (no repo_id) and a secondary repository (?repo_id=)", async ({ page }) => {
    await page.setViewportSize({ width: 1400, height: 900 });
    await desktopPerson(page, multiKey);
    await page.goto(`${multi.page}#/threads/${threadOf}`);
    const tree = await openExplorer(page);
    const sidebar = page.getByRole("navigation", { name: "Workspace" });
    const repoChip = sidebar.getByRole("button", { name: /^Repository:/ });
    await expect(repoChip).toHaveAccessibleName(`Repository: ${primaryName}`);
    await expect(tree.getByRole("treeitem", { name: named("notes.txt") })).toBeVisible();

    // Primary repository: create, rename, and delete send repo-relative paths with no repo_id.
    const primaryField = await beginCreate(page, "New file");
    await primaryField.fill("primary-created.txt");
    const primaryCreated = await sendRepoMutate(
      page,
      null,
      { action: "create_file", path: "primary-created.txt" },
      () => primaryField.press("Enter"),
    );
    expect(primaryCreated.status()).toBe(204);
    expect(existsSync(join(primaryWorktree, "primary-created.txt"))).toBe(true);
    expect(existsSync(join(secondWorktree, "primary-created.txt"))).toBe(false);

    const primaryNotes = tree.getByRole("treeitem", { name: named("notes.txt") });
    await primaryNotes.focus();
    await page.keyboard.press("F2");
    const primaryRename = tree.getByRole("textbox", { name: "Rename notes.txt", exact: true });
    await primaryRename.fill("primary-renamed.txt");
    const primaryRenamed = await sendRepoMutate(
      page,
      null,
      { action: "move", path: "notes.txt", destination: "primary-renamed.txt" },
      () => primaryRename.press("Enter"),
    );
    expect(primaryRenamed.status()).toBe(204);
    expect(existsSync(join(primaryWorktree, "notes.txt"))).toBe(false);
    expect(readFileSync(join(primaryWorktree, "primary-renamed.txt"), "utf8")).toBe("primary notes\n");
    expect(readFileSync(join(secondWorktree, "notes.txt"), "utf8")).toBe("second notes\n");

    const primaryCreatedRow = tree.getByRole("treeitem", { name: named("primary-created.txt") });
    await primaryCreatedRow.focus();
    await page.keyboard.press("Delete");
    const primaryDeleteDialog = page.getByRole("dialog", { name: "Delete primary-created.txt?", exact: true });
    const primaryDeleted = await sendRepoMutate(
      page,
      null,
      { action: "delete", path: "primary-created.txt" },
      () => primaryDeleteDialog.getByRole("button", { name: "Delete primary-created.txt", exact: true }).click(),
    );
    expect(primaryDeleted.status()).toBe(204);
    expect(existsSync(join(primaryWorktree, "primary-created.txt"))).toBe(false);

    // Switch to the secondary repository: create, rename, and delete send ?repo_id=secondRepoId and repo-relative paths.
    await repoChip.click();
    await page.getByRole("menu", { name: "Repository" }).getByRole("menuitem", { name: secondName }).click();
    await expect(repoChip).toHaveAccessibleName(`Repository: ${secondName}`);
    await expect(tree.getByRole("treeitem", { name: named("notes.txt") })).toBeVisible();

    const secondField = await beginCreate(page, "New file");
    await secondField.fill("second-created.txt");
    const secondCreated = await sendRepoMutate(
      page,
      secondRepoId,
      { action: "create_file", path: "second-created.txt" },
      () => secondField.press("Enter"),
    );
    expect(secondCreated.status()).toBe(204);
    expect(existsSync(join(secondWorktree, "second-created.txt"))).toBe(true);
    expect(existsSync(join(primaryWorktree, "second-created.txt"))).toBe(false);

    const secondNotes = tree.getByRole("treeitem", { name: named("notes.txt") });
    await secondNotes.focus();
    await page.keyboard.press("F2");
    const secondRename = tree.getByRole("textbox", { name: "Rename notes.txt", exact: true });
    await secondRename.fill("second-renamed.txt");
    const secondRenamed = await sendRepoMutate(
      page,
      secondRepoId,
      { action: "move", path: "notes.txt", destination: "second-renamed.txt" },
      () => secondRename.press("Enter"),
    );
    expect(secondRenamed.status()).toBe(204);
    expect(existsSync(join(secondWorktree, "notes.txt"))).toBe(false);
    expect(readFileSync(join(secondWorktree, "second-renamed.txt"), "utf8")).toBe("second notes\n");
    expect(readFileSync(join(primaryWorktree, "primary-renamed.txt"), "utf8")).toBe("primary notes\n");

    const secondCreatedRow = tree.getByRole("treeitem", { name: named("second-created.txt") });
    await secondCreatedRow.focus();
    await page.keyboard.press("Delete");
    const secondDeleteDialog = page.getByRole("dialog", { name: "Delete second-created.txt?", exact: true });
    const secondDeleted = await sendRepoMutate(
      page,
      secondRepoId,
      { action: "delete", path: "second-created.txt" },
      () => secondDeleteDialog.getByRole("button", { name: "Delete second-created.txt", exact: true }).click(),
    );
    expect(secondDeleted.status()).toBe(204);
    expect(existsSync(join(secondWorktree, "second-created.txt"))).toBe(false);
  });
});

test.describe("without the person key", () => {
  test.describe.configure({ mode: "serial", timeout: 60_000 });

  let keyed: Service;
  let key = "";
  let keyedThread = "";

  test.beforeAll(async () => {
    // The key is enforced here: a caller holding only the launch token is not a person.
    keyed = await startService({ fakeEngines: true, parentStdin: true, enforcePersonKey: true });
    key = keyed.personKey ?? "";
    if (!key) throw new Error("The desktop fixture did not receive a person key.");
    const workspace = await call(keyed, "GET", "/api/workspace", undefined, key);
    if ((workspace.body as { library?: { snapshot?: boolean } } | null)?.library?.snapshot) {
      expect((await call(keyed, "POST", "/api/workspace/setup", {}, key)).status).toBeLessThan(300);
    }
    const project = (await call(keyed, "POST", "/api/projects/add", { path: keyed.repo }, key)).body as { id: string };
    expect((await call(keyed, "POST", `/api/projects/${project.id}/trust`, undefined, key)).status).toBeLessThan(300);
    const engines = (await call(keyed, "GET", "/api/engines", undefined, key)).body as unknown as { id: string }[];
    const thread = await call(
      keyed,
      "POST",
      "/api/threads",
      { project_id: project.id, engine: engines[0]?.id ?? "codex", title: "Keyed", model: null, worktree: null, skill_profile: null },
      key,
    );
    expect(thread.status).toBeLessThan(300);
    keyedThread = (thread.body as unknown as { id: string }).id;
  });
  test.afterAll(() => keyed.stop());

  test("a create, rename and delete sent with only the launch token are refused as person_required and change nothing", async () => {
    const route = `/api/threads/${keyedThread}/files/mutate`;
    const readme = join(keyed.repo, "README.md");
    const before = readFileSync(readme, "utf8");

    for (const action of [
      { action: "create_file", path: "unkeyed.txt" },
      { action: "create_directory", path: "unkeyed-dir" },
      { action: "move", path: "README.md", destination: "moved.md" },
      { action: "delete", path: "README.md" },
    ]) {
      const refused = await call(keyed, "POST", route, action);
      expect(refused.status, JSON.stringify(action)).toBe(403);
      expect(refused.body).toMatchObject({ code: "person_required" });
    }
    expect(existsSync(join(keyed.repo, "unkeyed.txt"))).toBe(false);
    expect(existsSync(join(keyed.repo, "unkeyed-dir"))).toBe(false);
    expect(existsSync(join(keyed.repo, "moved.md"))).toBe(false);
    expect(readFileSync(readme, "utf8")).toBe(before);

    // The same write with this launch's key is accepted, so the refusal above was about the key and nothing else.
    const accepted = await call(keyed, "POST", route, { action: "create_file", path: "unkeyed.txt" }, key);
    expect(accepted.status).toBe(204);
    expect(existsSync(join(keyed.repo, "unkeyed.txt"))).toBe(true);
  });
});
