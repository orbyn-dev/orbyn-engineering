import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { projectSettingsUrl, startProject, type Service } from "./service";

/**
 * F70 & t3gap-repos-scan-dialog: the Settings › Projects › Repositories scan and `.code-workspace` import dialogs,
 * through a real `orbynd` with `ORBYN_MULTI_REPO=1` and a real browser.
 *
 * The scan route is Person-class and writes nothing: a real folder's Git children are listed as a batch checklist, and
 * confirming adds selected rows (`add-folder`) and prompts to trust each untrusted one (`trust`). Then a real
 * `.code-workspace` file the test writes is scanned: its folders are listed, the folder outside the file's own folder
 * is refused and disabled, and the addable folder is added and trusted. Each step reads the service's repository list
 * back, so the browser's own writes are the only ones that change it. Nothing is routed, slowed, stubbed or skipped.
 */

test.setTimeout(90_000);

const WINDOW = { width: 1500, height: 1000 };

let service: Service;
let projectId = "";
/** A real folder of two Git repositories, scanned as a plain folder: no `.code-workspace` file sits at its top. */
let scanRoot = "";
let scanOne = "";
let scanTwo = "";
/** The folder of a real `.code-workspace` file: one Git folder inside it, one Git folder of its parent (outside), one missing. */
let importRoot = "";
let importRepo = "";
let outsideRepo = "";
let workspaceFile = "";

/** A real Git repository with one commit on main, inside `parent`. */
function makeRepo(parent: string, name: string): string {
  const path = join(parent, name);
  mkdirSync(path);
  writeFileSync(join(path, "README.md"), `# ${name}\n`);
  for (const args of [["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First"]]) {
    execFileSync("git", args, { cwd: path, stdio: "ignore" });
  }
  return path;
}

interface RepoRow {
  id: string;
  name: string;
  path: string;
  branch: string | null;
  trusted: boolean;
}
interface RepoScan {
  path: string;
  code_workspace_file: string | null;
  folders: { name: string; path: string; is_git: boolean; source: string; in_project: boolean; refused: string | null }[];
}
interface Write {
  kind: "scan" | "add-folder" | "trust";
  pathname: string;
  body: Record<string, unknown> | null;
}

/**
 * The dialog's own writes, in order, observed on the real requests the browser sends: the scan (which writes nothing) and, per
 * added row, one `add-folder` and then one `trust`. A listen, not a route or a stub.
 */
function watchWrites(page: Page): Write[] {
  const writes: Write[] = [];
  page.on("request", (request) => {
    if (request.method() !== "POST") return;
    const pathname = new URL(request.url()).pathname;
    if (!/^\/api\/projects\/[^/]+\/repos\/(scan|add-folder|[^/]+\/trust)$/.test(pathname)) return;
    const kind = pathname.endsWith("/repos/scan") ? "scan" : pathname.endsWith("/repos/add-folder") ? "add-folder" : "trust";
    const body = request.postData();
    writes.push({ kind, pathname, body: body === null ? null : (JSON.parse(body) as Record<string, unknown>) });
  });
  return writes;
}

const repositories = (page: Page) => page.getByRole("region", { name: "Repositories" });
const serviceRepos = async (): Promise<RepoRow[]> => (await service.api<{ repositories: RepoRow[] }>("GET", `/api/projects/${projectId}/repos`)).repositories;

test.beforeAll(async () => {
  // builtUi: false: needs the dev-preview person key, which a production build lacks without a desktop shell (Trust and write actions stay hidden)
  ({ service, projectId } = await startProject({ multiRepo: true, fakeEngines: true, builtUi: false }));
  const root = dirname(service.dataDir);
  scanRoot = join(root, "scan-root");
  mkdirSync(scanRoot);
  scanOne = makeRepo(scanRoot, "scan-one");
  scanTwo = makeRepo(scanRoot, "scan-two");
  importRoot = join(root, "import-root");
  mkdirSync(importRoot);
  importRepo = makeRepo(importRoot, "import-repo");
  outsideRepo = makeRepo(root, "import-outside");
  workspaceFile = join(importRoot, "evidence.code-workspace");
  writeFileSync(workspaceFile, JSON.stringify({ folders: [{ path: "import-repo" }, { path: outsideRepo }, { path: "missing-folder" }] }));
});
test.afterAll(() => service.stop());
test.beforeEach(async ({ page }) => {
  await page.setViewportSize(WINDOW);
});

test("Settings scans a real folder, adds one listed row with one write and trusts it", async ({ page }) => {
  const writes = watchWrites(page);
  await page.goto(await projectSettingsUrl(service, projectId));
  const section = repositories(page);
  await expect(section).toBeVisible();
  await expect(section.getByRole("listitem")).toHaveCount(1);
  expect((await serviceRepos()).map((row) => row.name)).toEqual(["my-repo"]);

  // The dialog reads no folder and writes nothing until the person asks for a scan.
  await section.getByRole("button", { name: "Add repository" }).click();
  await page.getByRole("menuitem", { name: "Scan a folder…" }).click();
  const dialog = page.getByRole("dialog", { name: "Scan a folder for repositories" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("region", { name: "Scan results" })).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: "Add 0 repositories" })).toBeDisabled();
  expect(writes).toEqual([]);

  await dialog.getByLabel("Folder or .code-workspace file").fill(scanRoot);
  const scanning = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${projectId}/repos/scan`);
  await dialog.getByRole("button", { name: "Scan", exact: true }).click();
  const scan = (await (await scanning).json()) as RepoScan;
  expect(scan.path).toBe(scanRoot);
  expect(writes.map((write) => write.kind)).toEqual(["scan"]);
  expect(writes[0]?.body).toEqual({ path: scanRoot });

  // The result rows are the real folder's: name, path, Git, and Child pills, batch-checked by default.
  const results = dialog.getByRole("region", { name: "Scan results" });
  await expect(results).toBeVisible();
  await expect(results.getByRole("listitem")).toHaveCount(2);
  const one = results.getByRole("listitem").filter({ hasText: "scan-one" });
  const two = results.getByRole("listitem").filter({ hasText: "scan-two" });
  const oneCheck = one.getByRole("checkbox");
  const twoCheck = two.getByRole("checkbox");
  await expect(one.locator(".repos-scan-name")).toHaveText("scan-one");
  await expect(one.locator(".repos-scan-path")).toHaveText(scanOne);
  await expect(one.getByText("Git", { exact: true })).toBeVisible();
  await expect(one.getByText("Child", { exact: true })).toBeVisible();
  await expect(oneCheck).toBeChecked();
  await expect(oneCheck).toBeEnabled();
  await expect(two.locator(".repos-scan-path")).toHaveText(scanTwo);
  await expect(twoCheck).toBeChecked();
  await expect(twoCheck).toBeEnabled();
  await expect(dialog.getByText("2 selected · asks to trust after adding")).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Add 2 repositories" })).toBeEnabled();
  // The scan wrote nothing: the project still holds its own folder only.
  expect((await serviceRepos()).map((row) => row.name)).toEqual(["my-repo"]);

  // Deselect scan-two so confirming adds only scan-one (one add-folder write). The service answers untrusted.
  await twoCheck.uncheck();
  await expect(twoCheck).not.toBeChecked();
  await expect(dialog.getByText("1 selected · asks to trust after adding")).toBeVisible();
  const adding = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${projectId}/repos/add-folder`);
  await dialog.getByRole("button", { name: "Add 1 repository" }).click();
  const added = (await (await adding).json()) as RepoRow;
  expect(added.name).toBe("scan-one");
  expect(added.path).toBe(scanOne);
  expect(added.branch).toBe("main");
  expect(added.trusted).toBe(false);
  expect(writes.map((write) => write.kind)).toEqual(["scan", "add-folder"]);
  expect(writes[1]?.body).toEqual({ path: scanOne });
  expect((await serviceRepos()).map((row) => [row.name, row.trusted])).toEqual([["my-repo", true], ["scan-one", false]]);

  // Trust opens automatically for the added untrusted row; confirming writes trust and closes both dialogs.
  const prompt = page.getByRole("dialog", { name: "Trust scan-one?" });
  await expect(prompt).toBeVisible();
  await expect(prompt).toContainText("Agents can read files, run commands and edit code in this folder.");
  await expect(prompt).toContainText("Trusting this folder does not trust the project's other repositories.");
  const trusting = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${projectId}/repos/${added.id}/trust`);
  await prompt.getByRole("button", { name: "Trust folder", exact: true }).click();
  expect(((await (await trusting).json()) as RepoRow).trusted).toBe(true);
  await expect(prompt).toHaveCount(0);
  await expect(dialog).toHaveCount(0);
  expect(writes.map((write) => write.kind)).toEqual(["scan", "add-folder", "trust"]);
  expect(writes[2]?.pathname).toBe(`/api/projects/${projectId}/repos/${added.id}/trust`);
  expect(writes[2]?.body).toBeNull();
  expect((await serviceRepos()).map((row) => [row.name, row.trusted])).toEqual([["my-repo", true], ["scan-one", true]]);

  // The section lists the added repository with the branch the service answered and its trust state.
  await expect(section.getByRole("listitem")).toHaveCount(2);
  const row = section.getByRole("listitem").filter({ hasText: "scan-one" });
  await expect(row.locator(".repos-name")).toHaveText("scan-one");
  await expect(row.locator(".repos-path")).toHaveText(scanOne);
  await expect(row.locator(".repos-branch")).toHaveText("main");
  await expect(row.getByText("Trusted", { exact: true })).toBeVisible();

  // Re-scanning marks scan-one as In project with a disabled checkbox; Cancel closes without writing.
  await section.getByRole("button", { name: "Add repository" }).click();
  await page.getByRole("menuitem", { name: "Scan a folder…" }).click();
  const rescanDialog = page.getByRole("dialog", { name: "Scan a folder for repositories" });
  await rescanDialog.getByLabel("Folder or .code-workspace file").fill(scanRoot);
  const rescanning = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${projectId}/repos/scan`);
  await rescanDialog.getByRole("button", { name: "Scan", exact: true }).click();
  await rescanning;
  const rescanResults = rescanDialog.getByRole("region", { name: "Scan results" });
  const rescanOne = rescanResults.getByRole("listitem").filter({ hasText: "scan-one" });
  const rescanTwo = rescanResults.getByRole("listitem").filter({ hasText: "scan-two" });
  await expect(rescanOne.getByRole("checkbox")).toBeChecked();
  await expect(rescanOne.getByRole("checkbox")).toBeDisabled();
  await expect(rescanOne.getByText("In project", { exact: true })).toBeVisible();
  await expect(rescanTwo.getByRole("checkbox")).toBeChecked();
  await expect(rescanTwo.getByRole("checkbox")).toBeEnabled();
  await expect(rescanDialog.getByRole("button", { name: "Add 1 repository" })).toBeEnabled();
  await rescanDialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(rescanDialog).toHaveCount(0);
  expect((await serviceRepos()).map((entry) => [entry.name, entry.trusted])).toEqual([["my-repo", true], ["scan-one", true]]);
});

test("Settings imports a real .code-workspace file, refuses a folder outside it, and adds one listed row with one write then trusts it", async ({ page }) => {
  const writes = watchWrites(page);
  await page.goto(await projectSettingsUrl(service, projectId));
  const section = repositories(page);
  await expect(section).toBeVisible();
  const before = await serviceRepos();
  expect(before.map((row) => row.name)).not.toContain("import-repo");

  await section.getByRole("button", { name: "Add repository" }).click();
  await page.getByRole("menuitem", { name: "Import a .code-workspace file…" }).click();
  const dialog = page.getByRole("dialog", { name: "Scan a folder for repositories" });
  await expect(dialog).toBeVisible();
  expect(writes).toEqual([]);

  await dialog.getByLabel("Folder or .code-workspace file").fill(workspaceFile);
  const reading = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${projectId}/repos/scan`);
  await dialog.getByRole("button", { name: "Scan", exact: true }).click();
  const scan = (await (await reading).json()) as RepoScan;
  expect(scan.code_workspace_file).toBe("evidence.code-workspace");
  expect(writes.map((write) => write.kind)).toEqual(["scan"]);
  expect(writes[0]?.body).toEqual({ path: workspaceFile });

  // The rows are the file's real folders: the one inside is checked, refused ones are disabled with Refused · <reason>.
  await expect(dialog.locator(".repos-scan-workspace")).toHaveText("Workspace file: evidence.code-workspace · Scanned folders start untrusted.");
  const results = dialog.getByRole("region", { name: "Scan results" });
  await expect(results).toBeVisible();
  await expect(results.getByRole("listitem")).toHaveCount(3);
  const inside = results.getByRole("listitem").filter({ hasText: "import-repo" });
  const outside = results.getByRole("listitem").filter({ hasText: "import-outside" });
  const missing = results.getByRole("listitem").filter({ hasText: "missing-folder" });
  await expect(inside.locator(".repos-scan-path")).toHaveText(importRepo);
  await expect(inside.getByText("Git", { exact: true })).toBeVisible();
  await expect(inside.getByText("Workspace", { exact: true })).toBeVisible();
  await expect(inside.getByRole("checkbox")).toBeChecked();
  await expect(inside.getByRole("checkbox")).toBeEnabled();
  await expect(outside).toContainText("Resolves outside the workspace file’s folder; pick it with Add folder.");
  await expect(outside.getByText("Refused · outside", { exact: true })).toBeVisible();
  await expect(outside.getByText("Workspace", { exact: true })).toBeVisible();
  await expect(outside.getByRole("checkbox")).not.toBeChecked();
  await expect(outside.getByRole("checkbox")).toBeDisabled();
  await expect(missing).toContainText("Folder does not exist on disk.");
  await expect(missing.getByText("Refused · missing", { exact: true })).toBeVisible();
  await expect(missing.getByText("Workspace", { exact: true })).toBeVisible();
  await expect(missing.getByRole("checkbox")).not.toBeChecked();
  await expect(missing.getByRole("checkbox")).toBeDisabled();
  await expect(dialog.getByText("1 selected · asks to trust after adding")).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Add 1 repository" })).toBeEnabled();
  // Reading a workspace file wrote nothing.
  expect((await serviceRepos()).map((row) => row.name)).toEqual(before.map((row) => row.name));

  const adding = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${projectId}/repos/add-folder`);
  await dialog.getByRole("button", { name: "Add 1 repository" }).click();
  const added = (await (await adding).json()) as RepoRow;
  expect(added.name).toBe("import-repo");
  expect(added.path).toBe(importRepo);
  expect(added.branch).toBe("main");
  expect(added.trusted).toBe(false);
  expect(writes.map((write) => write.kind)).toEqual(["scan", "add-folder"]);
  expect(writes[1]?.body).toEqual({ path: importRepo });
  expect((await serviceRepos()).map((row) => [row.name, row.trusted])).toEqual([...before.map((row): [string, boolean] => [row.name, row.trusted]), ["import-repo", false]]);

  const prompt = page.getByRole("dialog", { name: "Trust import-repo?" });
  await expect(prompt).toBeVisible();
  const trusting = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/projects/${projectId}/repos/${added.id}/trust`);
  await prompt.getByRole("button", { name: "Trust folder", exact: true }).click();
  expect(((await (await trusting).json()) as RepoRow).trusted).toBe(true);
  await expect(prompt).toHaveCount(0);
  await expect(dialog).toHaveCount(0);
  expect(writes.map((write) => write.kind)).toEqual(["scan", "add-folder", "trust"]);
  expect((await serviceRepos()).map((row) => [row.name, row.trusted])).toContainEqual(["import-repo", true]);

  await expect(section.getByRole("listitem")).toHaveCount(before.length + 1);
  const row = section.getByRole("listitem").filter({ hasText: "import-repo" });
  await expect(row.locator(".repos-path")).toHaveText(importRepo);
  await expect(row.locator(".repos-branch")).toHaveText("main");
  await expect(row.getByText("Trusted", { exact: true })).toBeVisible();
});
