import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

let service: Service;
let projectId = "";

const git = (...args: string[]) => execFileSync("git", args, { cwd: service.repo });

const commit = (message: string) => {
  git("add", ".");
  git("-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-qm", message);
};

test.beforeAll(async () => {
  ({ service, projectId } = await startProject());
});
test.afterAll(async () => {
  await service?.stop();
});

const thread = (title: string) =>
  service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    model: null,
    title,
    worktree: null,
    skill_profile: null,
  });

const STAGED_TIP = "Staged: unstage it in your Git tool first";
const PARTIAL_TIP = "Partly staged: unstage it in your Git tool first";

test("E17: staged and partly staged hunks disable hunk edits with tooltips while unstaged hunks stay editable", async ({ page }) => {
  const twoHunksPath = join(service.repo, "a-two-hunks.txt");
  const partialPath = join(service.repo, "b-partial.txt");
  const baseLines = Array.from({ length: 40 }, (_, index) => `line ${index + 1}`);
  writeFileSync(twoHunksPath, `${baseLines.join("\n")}\n`);
  writeFileSync(partialPath, "alpha\nbeta\ngamma\n");
  commit("Staging base");

  // Top edit in a-two-hunks.txt is staged; bottom edit stays unstaged -> ["staged", "none"].
  const withTopEdit = `${baseLines.join("\n")}\n`.replace("line 3\n", "THREE\n");
  writeFileSync(twoHunksPath, withTopEdit);
  git("add", "a-two-hunks.txt");
  const twoHunksDisk = withTopEdit.replace("line 38\n", "THIRTY-EIGHT\n");
  writeFileSync(twoHunksPath, twoHunksDisk);

  // b-partial.txt has a staged line edited again in the working tree -> ["partial"].
  writeFileSync(partialPath, "alpha\nBETA_STAGED\ngamma\n");
  git("add", "b-partial.txt");
  const partialDisk = "alpha\nBETA_WORKING\ngamma\n";
  writeFileSync(partialPath, partialDisk);

  const { id } = await thread("Hunk staging");
  const diffFromApi = await service.api<{ path: string; hunk_staging?: string[] }[]>("GET", `/api/threads/${id}/diff`);
  expect(diffFromApi.find((entry) => entry.path === "a-two-hunks.txt")?.hunk_staging).toEqual(["staged", "none"]);
  expect(diffFromApi.find((entry) => entry.path === "b-partial.txt")?.hunk_staging).toEqual(["partial"]);

  const putRequests: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "PUT" && request.url().includes(`/api/threads/${id}/files/content`)) {
      putRequests.push(request.url());
    }
  });

  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${id}`);
  await openPanelTab(page, "Changes");

  await page.locator("[data-diff-row='a-two-hunks.txt']").click();
  const fileA = page.locator("[data-diff-file='a-two-hunks.txt']");
  await expect(fileA).toBeVisible();
  const headersA = fileA.locator(".pd-hh");
  await expect(headersA).toHaveCount(2);

  // Hunk 0 ("staged"): Revert hunk and Edit a line disabled with staged label/title; Copy hunk enabled.
  const stagedHeader = headersA.nth(0);
  await stagedHeader.scrollIntoViewIfNeeded();
  await stagedHeader.hover();
  const stagedRevert = stagedHeader.getByRole("button", { name: "Revert hunk (staged: unstage it first)", exact: true });
  const stagedEdit = stagedHeader.getByRole("button", { name: "Edit a line (staged: unstage it first)", exact: true });
  const stagedCopy = stagedHeader.getByRole("button", { name: "Copy hunk", exact: true });
  await expect(stagedRevert).toHaveText("Revert hunk");
  await expect(stagedRevert).toBeDisabled();
  await expect(stagedRevert).toHaveAttribute("title", STAGED_TIP);
  await expect(stagedRevert).toHaveAttribute("aria-description", STAGED_TIP);
  await expect(stagedEdit).toBeDisabled();
  await expect(stagedEdit).toHaveAttribute("title", STAGED_TIP);
  await expect(stagedEdit).toHaveAttribute("aria-description", STAGED_TIP);
  await expect(stagedCopy).toBeEnabled();
  await expect(stagedCopy).toHaveAttribute("title", "Copy hunk");

  // Hunk 1 ("none"): Revert hunk, Edit a line, and Copy hunk are all enabled.
  const unstagedHeader = headersA.nth(1);
  await unstagedHeader.scrollIntoViewIfNeeded();
  await unstagedHeader.hover();
  const unstagedRevert = unstagedHeader.getByRole("button", { name: "Revert hunk", exact: true });
  const unstagedEdit = unstagedHeader.getByRole("button", { name: "Edit a line", exact: true });
  const unstagedCopy = unstagedHeader.getByRole("button", { name: "Copy hunk", exact: true });
  await expect(unstagedRevert).toHaveText("Revert hunk");
  await expect(unstagedRevert).toBeEnabled();
  await expect(unstagedRevert).not.toHaveAttribute("title");
  await expect(unstagedEdit).toBeEnabled();
  await expect(unstagedEdit).toHaveAttribute("title", "Edit a line");
  await expect(unstagedCopy).toBeEnabled();
  await expect(unstagedCopy).toHaveAttribute("title", "Copy hunk");

  // Edit line buttons appear only under hunk 1 ("none"), never under hunk 0 ("staged").
  const secondHeaderRow = Number(await unstagedHeader.getAttribute("data-row"));
  expect(Number.isFinite(secondHeaderRow)).toBe(true);
  const editLineButtons = fileA.getByRole("button", { name: /^Edit line \d+$/ });
  await expect(editLineButtons.first()).toBeVisible();
  const editLineRows = await editLineButtons.evaluateAll((buttons) =>
    buttons.map((button) => Number(button.closest("[data-row]")?.getAttribute("data-row"))),
  );
  expect(editLineRows.length).toBeGreaterThan(0);
  expect(editLineRows.every((row) => row > secondHeaderRow)).toBe(true);

  // Clicking disabled staged controls or double-clicking the staged line opens nothing and writes nothing.
  await stagedHeader.scrollIntoViewIfNeeded();
  await stagedHeader.hover();
  await stagedRevert.click({ force: true });
  await stagedEdit.click({ force: true });
  await fileA.locator(".l.add code", { hasText: "THREE" }).dblclick();
  await expect(page.getByRole("dialog", { name: "Revert this hunk?" })).toHaveCount(0);
  await expect(fileA.getByRole("textbox", { name: /^Edit line/ })).toHaveCount(0);

  // Second file: partly staged hunk ("partial").
  await page.locator("[data-diff-row='b-partial.txt']").click();
  const fileB = page.locator("[data-diff-file='b-partial.txt']");
  await expect(fileB).toBeVisible();
  const headersB = fileB.locator(".pd-hh");
  await expect(headersB).toHaveCount(1);

  const partialHeader = headersB.first();
  await partialHeader.scrollIntoViewIfNeeded();
  await partialHeader.hover();
  const partialRevert = partialHeader.getByRole("button", { name: "Revert hunk (partly staged: unstage it first)", exact: true });
  const partialEdit = partialHeader.getByRole("button", { name: "Edit a line (partly staged: unstage it first)", exact: true });
  const partialCopy = partialHeader.getByRole("button", { name: "Copy hunk", exact: true });
  await expect(partialRevert).toHaveText("Revert hunk");
  await expect(partialRevert).toBeDisabled();
  await expect(partialRevert).toHaveAttribute("title", PARTIAL_TIP);
  await expect(partialRevert).toHaveAttribute("aria-description", PARTIAL_TIP);
  await expect(partialEdit).toBeDisabled();
  await expect(partialEdit).toHaveAttribute("title", PARTIAL_TIP);
  await expect(partialEdit).toHaveAttribute("aria-description", PARTIAL_TIP);
  await expect(partialCopy).toBeEnabled();
  await expect(partialCopy).toHaveAttribute("title", "Copy hunk");
  await expect(fileB.getByRole("button", { name: /^Edit line \d+$/ })).toHaveCount(0);

  await partialRevert.click({ force: true });
  await partialEdit.click({ force: true });
  await fileB.locator(".l.add code", { hasText: "BETA_WORKING" }).dblclick();
  await expect(page.getByRole("dialog", { name: "Revert this hunk?" })).toHaveCount(0);
  await expect(fileB.getByRole("textbox", { name: /^Edit line/ })).toHaveCount(0);

  expect(putRequests).toEqual([]);
  expect(readFileSync(twoHunksPath, "utf8")).toBe(twoHunksDisk);
  expect(readFileSync(partialPath, "utf8")).toBe(partialDisk);
});

test("Pass 504 changes-staged: Staged scope shows staged-only hunks with Unstage hunk and Copy hunk while disabling line edits with Unstage to edit", async ({ page }) => {
  const stagedFile = join(service.repo, "c-staged-scope.txt");
  const unstagedFile = join(service.repo, "d-unstaged-only.txt");
  const baseLines = Array.from({ length: 40 }, (_, index) => `row ${index + 1}`);
  writeFileSync(stagedFile, `${baseLines.join("\n")}\n`);
  writeFileSync(unstagedFile, "one\n");
  commit("Staged scope base");

  // Stage top hunk of c-staged-scope.txt, leave bottom hunk unstaged, and edit d-unstaged-only.txt unstaged only.
  const withTop = `${baseLines.join("\n")}\n`.replace("row 3\n", "ROW_THREE\n");
  writeFileSync(stagedFile, withTop);
  git("add", "c-staged-scope.txt");
  const diskContent = withTop.replace("row 38\n", "ROW_THIRTY_EIGHT\n");
  writeFileSync(stagedFile, diskContent);
  writeFileSync(unstagedFile, "two\n");

  const { id } = await thread("Staged scope");
  const stagedApi = await service.api<{ path: string; hunk_staging?: string[]; patch: string }[]>("GET", `/api/threads/${id}/diff?scope=staged`);
  expect(stagedApi.map((entry) => entry.path)).toEqual(["c-staged-scope.txt"]);
  expect(stagedApi[0]?.hunk_staging).toEqual(["staged"]);
  expect(stagedApi[0]?.patch).toContain("ROW_THREE");
  expect(stagedApi[0]?.patch).not.toContain("ROW_THIRTY_EIGHT");

  const putRequests: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "PUT" && request.url().includes(`/api/threads/${id}/files/content`)) {
      putRequests.push(request.url());
    }
  });

  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${id}`);
  await openPanelTab(page, "Changes");

  await page.getByRole("button", { name: "Scope: Working tree" }).click();
  await page.getByRole("menuitem", { name: "Staged", exact: true }).click();
  await expect(page.getByRole("button", { name: "Scope: Staged" })).toBeVisible();

  await expect(page.locator("[data-diff-row='c-staged-scope.txt']")).toBeVisible();
  await expect(page.locator("[data-diff-row='d-unstaged-only.txt']")).toHaveCount(0);

  const file = page.locator("[data-diff-file='c-staged-scope.txt']");
  await expect(file).toBeVisible();
  await expect(file.locator(".pd-hh")).toHaveCount(1);
  await expect(file).toContainText("ROW_THREE");
  await expect(file).not.toContainText("ROW_THIRTY_EIGHT");

  const header = file.locator(".pd-hh").first();
  await header.scrollIntoViewIfNeeded();
  await header.hover();
  const unstageButton = header.getByRole("button", { name: "Unstage hunk", exact: true });
  const editLineHeader = header.getByRole("button", { name: "Edit a line", exact: true });
  const copyButton = header.getByRole("button", { name: "Copy hunk", exact: true });
  await expect(unstageButton).toBeEnabled();
  await expect(copyButton).toBeEnabled();
  await expect(editLineHeader).toBeDisabled();
  await expect(editLineHeader).toHaveAttribute("title", "Unstage to edit");
  await expect(editLineHeader).toHaveAttribute("aria-description", "Unstage to edit");

  const linePens = file.getByRole("button", { name: /^Edit line \d+$/ });
  await expect(linePens.first()).toBeDisabled();
  await expect(linePens.first()).toHaveAttribute("title", "Unstage to edit");
  await expect(linePens.first()).toHaveAttribute("aria-description", "Unstage to edit");

  await file.locator(".l.add code", { hasText: "ROW_THREE" }).dblclick();
  await expect(file.getByRole("textbox", { name: /^Edit line/ })).toHaveCount(0);
  expect(putRequests).toEqual([]);

  // Unstage the hunk via UI; Staged scope becomes empty while disk keeps both edits.
  await unstageButton.click();
  const changes = page.getByRole("tabpanel", { name: "Changes", exact: true });
  await expect(changes.getByRole("button", { name: "Scope: Staged" })).toBeVisible();
  await expect(changes.getByRole("heading", { name: "No staged changes", exact: true })).toBeVisible();
  await expect(changes.getByRole("button", { name: "Show Working tree changes" })).toBeEnabled();
  expect(git("diff", "--cached", "--name-only").toString().trim()).toBe("");
  expect(readFileSync(stagedFile, "utf8")).toBe(diskContent);
});
