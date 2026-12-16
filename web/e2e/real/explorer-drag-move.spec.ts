import { expect, test, type Locator, type Page, type Request } from "@playwright/test";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { desktopPerson } from "./desktop-person";
import { openExplorer, startProject, type Service } from "./service";

/** Native Code Explorer moves against a real checkout, with no conversation or thread fixture. */
test.describe.configure({ mode: "serial" });

let service: Service;
let projectId: string;
let personKey: string;
let mutatePath: string;
let revision: string;
const projectPath = (...parts: string[]) => join(service.repo, ...parts);
const explorer = (page: Page) => page.getByRole("complementary", { name: "Explorer" });
const row = (page: Page, path: string) => explorer(page).locator(`.code-row[title="${path}"]`);
const root = (page: Page) => explorer(page).getByRole("button", { name: "Checkout root" });

test.beforeAll(async () => {
  const started = await startProject({ fakeEngines: true, parentStdin: true });
  service = started.service;
  projectId = started.projectId;
  personKey = service.personKey ?? "";
  writeFileSync(projectPath("README.md"), "# Explorer drag moves\n");
  mkdirSync(projectPath("docs"));
  writeFileSync(projectPath("docs", "one.md"), "first\n");
  writeFileSync(projectPath("docs", "two.md"), "second\n");
  writeFileSync(projectPath("blocked.txt"), "source stays\n");
  writeFileSync(projectPath("docs", "blocked.txt"), "target stays\n");
  const roots = await service.api<{ worktrees: { id: string; is_main: boolean; checkout_revision: string }[] }>(
    "GET", `/api/projects/${projectId}/worktrees?refresh=1`,
  );
  const main = roots.worktrees.find(item => item.is_main);
  if (!main?.checkout_revision) throw new Error("Expected a main checkout with a revision");
  revision = main.checkout_revision;
  mutatePath = `/api/projects/${projectId}/worktrees/${encodeURIComponent(main.id)}/file-actions`;
});
test.afterAll(() => service.stop());

test.beforeEach(async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1400, height: 900 });
  await desktopPerson(page, personKey);
  await page.goto(`${service.page}#/new/${projectId}`);
  await openExplorer(page, service.repo);
  await expect(row(page, "docs")).toHaveAttribute("draggable", "true");
});

const mutation = (request: Request) => request.method() === "POST" && /\/(file-actions|files\/mutate)$/.test(new URL(request.url()).pathname);

async function move(page: Page, path: string, target: Locator, destination: string) {
  const sent: Request[] = [];
  const capture = (request: Request) => { if (mutation(request)) sent.push(request); };
  page.on("request", capture);
  try {
    const answer = page.waitForResponse(response => mutation(response.request()));
    await row(page, path).dragTo(target);
    const response = await answer;
    const url = new URL(response.url());
    expect(url.pathname).toBe(mutatePath);
    expect(url.searchParams.get("checkout_revision")).toBe(revision);
    expect(response.request().postDataJSON()).toEqual({ action: "move", path, destination });
    expect((await response.request().allHeaders())["x-orbyn-person"] === personKey).toBe(true);
    expect(sent).toHaveLength(1);
    return response;
  } finally {
    page.off("request", capture);
  }
}

test("a file dropped on a folder lands under the unfolded folder", async ({ page }) => {
  const docs = row(page, "docs");
  await expect(docs).toHaveAttribute("aria-expanded", "false");
  expect((await move(page, "README.md", docs, "docs/README.md")).status()).toBe(204);
  expect(existsSync(projectPath("README.md"))).toBe(false);
  expect(readFileSync(projectPath("docs", "README.md"), "utf8")).toBe("# Explorer drag moves\n");
  await expect(docs).toHaveAttribute("aria-expanded", "true");
  await expect(row(page, "docs/README.md")).toBeVisible();
  await expect(row(page, "README.md")).toBeDisabled();
});

test("a file dropped on Checkout root moves to the bare name", async ({ page }) => {
  await row(page, "docs").click();
  expect((await move(page, "docs/one.md", root(page), "one.md")).status()).toBe(204);
  expect(existsSync(projectPath("docs", "one.md"))).toBe(false);
  expect(readFileSync(projectPath("one.md"), "utf8")).toBe("first\n");
  await expect(row(page, "one.md")).toBeVisible();
  await expect(row(page, "docs/one.md")).toHaveCount(0);
});

test("an occupied destination leaves both files untouched", async ({ page }) => {
  const response = await move(page, "blocked.txt", row(page, "docs"), "docs/blocked.txt");
  expect(response.status()).toBe(400);
  expect(await response.json()).toMatchObject({ code: "invalid_input", message: "The destination already exists." });
  await expect(explorer(page).getByRole("alert")).toContainText("The destination already exists.");
  expect(readFileSync(projectPath("blocked.txt"), "utf8")).toBe("source stays\n");
  expect(readFileSync(projectPath("docs", "blocked.txt"), "utf8")).toBe("target stays\n");
});

test("dropping a folder on its parent or itself sends nothing", async ({ page }) => {
  const docs = row(page, "docs");
  const before = readdirSync(projectPath("docs")).sort();
  const sent: string[] = [];
  page.on("request", request => { if (mutation(request)) sent.push(request.url()); });
  await docs.dragTo(root(page));
  await docs.dragTo(docs);
  await expect(docs).toBeVisible();
  expect(sent).toEqual([]);
  expect(readdirSync(projectPath("docs")).sort()).toEqual(before);
  expect(readFileSync(projectPath("docs", "two.md"), "utf8")).toBe("second\n");
  expect(readFileSync(projectPath("docs", "blocked.txt"), "utf8")).toBe("target stays\n");
  expect(readFileSync(projectPath("blocked.txt"), "utf8")).toBe("source stays\n");
});

test("a folder over the 20,000-entry limit stays in place", async ({ page }) => {
  test.setTimeout(120_000);
  const big = projectPath("big");
  mkdirSync(big);
  for (let n = 0; n <= 20_000; n += 1) writeFileSync(join(big, `f${n}.txt`), "");
  await explorer(page).getByRole("button", { name: "Refresh files" }).click();
  const response = await move(page, "big", row(page, "docs"), "docs/big");
  expect(response.status()).toBe(400);
  expect(await response.json()).toMatchObject({ code: "invalid_input", message: "This folder is too large to move here." });
  await expect(explorer(page).getByRole("alert")).toContainText("This folder is too large to move here.");
  expect(existsSync(join(big, "f20000.txt"))).toBe(true);
  expect(existsSync(projectPath("docs", "big"))).toBe(false);
  expect(readdirSync(big)).toHaveLength(20_001);
});
