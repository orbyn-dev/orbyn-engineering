import { expect, test, type Page } from "@playwright/test";
import { openExplorer, openPanelTab } from "./real/workspace/contextPanel";

const project = "/Users/dev/code/orbyn-engineering-app";
const code = (page: Page) => page.getByRole("region", { name: "Code workspace" });
const tree = (page: Page) => code(page).getByRole("complementary", { name: "Explorer" });
const row = (page: Page, path: string) => tree(page).locator(`.code-row[title="${path}"]`);
const checkout = (page: Page) => page.locator('.code-checkout-pill[aria-haspopup="dialog"]');
const switcher = (page: Page) => page.getByRole("dialog", { name: "Switch folder or checkout" });
const views = (page: Page) => page.getByRole("tablist", { name: "Code workspace views" });
const editor = (page: Page, path: string) => code(page).getByRole("textbox", { name: path, exact: true });

test.beforeEach(async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
});

test("Code lists the project's checkouts and Chat has no duplicate file tree", async ({ page }) => {
  const panel = await openPanelTab(page);
  await panel.getByRole("button", { name: "Open a tab" }).click();
  await expect(page.getByRole("menuitem", { name: "Files", exact: true })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await openExplorer(page, project);
  await expect(row(page, "README.md")).toBeVisible();
  await checkout(page).click();
  await expect(switcher(page).getByRole("button", { name: "orbyn-engineering-app main", exact: true })).toHaveAttribute("data-selected", "true");
  await expect(switcher(page).getByRole("button", { name: /approval-timeout/ })).toBeVisible();
});

test("a folder is read only on expansion and the file opens in a named editor tab", async ({ page }) => {
  const reads: string[] = [];
  page.on("request", request => {
    const url = new URL(request.url());
    if (url.pathname.endsWith("/tree") && url.searchParams.get("path") === "src") reads.push(url.pathname);
  });
  await openExplorer(page, project);
  await expect(row(page, "src")).toHaveAttribute("aria-expanded", "false");
  expect(reads).toEqual([]);
  await row(page, "src").click();
  await row(page, "src/main.rs").click();
  expect(reads).toEqual(["/api/projects/p-app/worktrees/p-app-main/tree"]);
  const tab = code(page).getByRole("tab", { name: "main.rs" });
  await expect(tab).toHaveAttribute("aria-selected", "true");
  await expect(editor(page, "src/main.rs")).toContainText("// main");
  await expect(row(page, "src/main.rs")).toHaveAttribute("data-current", "true");
  await code(page).getByRole("button", { name: "Close src/main.rs" }).click();
  await expect(tab).toHaveCount(0);
});

test("switching checkout reads its own file and respects the running thread lock", async ({ page }) => {
  await openExplorer(page, project);
  await checkout(page).click();
  await switcher(page).getByRole("button", { name: /approval-timeout/ }).click();
  await expect(checkout(page).locator(".code-checkout-branch")).toHaveText("approval-timeout");
  await row(page, "README.md").click();
  await expect(editor(page, "README.md")).toContainText("// approval-timeout");
  await expect(code(page).getByText("Read only", { exact: true })).toBeVisible();
  await expect(tree(page).getByRole("button", { name: "New file" })).toBeDisabled();
});

test("missing checkouts cannot open and locked checkouts only allow reading", async ({ page }) => {
  await openExplorer(page, project);
  await checkout(page).click();
  const gone = switcher(page).getByRole("button", { name: /feat\/gone/ });
  await expect(gone).toContainText("Missing");
  await expect(gone).toBeDisabled();
  const locked = switcher(page).getByRole("button", { name: /feat\/locked/ });
  await expect(locked).toContainText("Locked");
  await locked.click();
  await row(page, "README.md").click();
  await expect(editor(page, "README.md")).toContainText("// feat/locked");
  await expect(editor(page, "README.md")).toHaveAttribute("contenteditable", "false");
  await expect(code(page).getByRole("button", { name: "Save file" })).toBeDisabled();
});

test("conflicts, deleted files and renames have distinct markers, folders do not", async ({ page }) => {
  await openExplorer(page, project);
  await row(page, "src").click();
  await row(page, "src/auth").click();
  await expect(row(page, "src/auth/token.ts").getByText("!")).toHaveCSS("font-weight", "600");
  const deleted = row(page, "src/auth/legacy.ts");
  await expect(deleted).toBeDisabled();
  await expect(deleted.locator(".nm")).toHaveCSS("text-decoration-line", "line-through");
  await expect(deleted).toContainText("D");
  await expect(row(page, "src/auth/login.ts")).toContainText("R");
  await expect(row(page, "src")).not.toContainText(/[MADRU!]$/);
});

test("a non-Git folder needs trust and has no checkouts or Git changes", async ({ page }) => {
  await openExplorer(page, project);
  await checkout(page).click();
  await switcher(page).getByRole("button", { name: /Switch folder/ }).click();
  await page.getByRole("dialog", { name: "Switch folder", exact: true }).getByRole("button", { name: /vendor-sdk/ }).click();
  await expect(tree(page)).toHaveCount(0);
  await code(page).getByRole("button", { name: "Trust folder" }).click();
  await expect(row(page, "index.html")).toBeVisible();
  await checkout(page).click();
  await expect(switcher(page)).toBeVisible();
  await expect(switcher(page).getByText("Checkouts", { exact: true })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await code(page).getByRole("button", { name: "Source Control" }).click();
  const changes = code(page).getByRole("complementary", { name: "Source Control" });
  await expect(changes.getByRole("heading", { name: "Not a Git repository" })).toBeVisible();
  await expect(changes.getByRole("button", { name: "Initialize Git" })).toBeVisible();
  await expect(changes.getByRole("button", { name: /^(Unstage|Stage) / })).toHaveCount(0);
});

test("a large folder pages after 200 children", async ({ page }) => {
  await openExplorer(page, project);
  await row(page, "src").click();
  await row(page, "src/generated").click();
  await expect(row(page, "src/generated/file-000.ts")).toBeVisible();
  await expect(tree(page).locator('[title^="src/generated/"]')).toHaveCount(200);
  const more = tree(page).getByRole("button", { name: "Show 60 more" });
  await more.click();
  await expect(row(page, "src/generated/file-259.ts")).toBeVisible();
  await expect(more).toHaveCount(0);
});

test("the service cap remains clear after paging and a filter narrows the folder", async ({ page }) => {
  await openExplorer(page, project);
  await row(page, "src").click();
  await row(page, "src/renders").click();
  for (const remaining of [800, 600, 400, 200]) {
    await tree(page).getByRole("button", { name: `Show ${remaining} more` }).click();
  }
  await expect(tree(page).getByText("1,000 of 3,482 shown")).toBeVisible();
  await tree(page).getByRole("textbox", { name: "Filter src/renders" }).fill("0999");
  await expect(tree(page).locator('[title^="src/renders/"]')).toHaveCount(1);
  await expect(row(page, "src/renders/frame-0999.png")).toBeVisible();
});

test("Code opens a checkout without creating a thread and can hide docked Chat", async ({ page }) => {
  await page.goto("/#/new/p-app");
  const created: string[] = [];
  page.on("request", request => {
    if (request.method() === "POST" && new URL(request.url()).pathname === "/api/threads") created.push(request.url());
  });
  await openExplorer(page, project);
  await row(page, "README.md").click();
  await expect(editor(page, "README.md")).toContainText("// main");
  await page.getByRole("button", { name: "Hide Chat pane" }).click();
  await expect(page.getByRole("button", { name: "Toggle Chat" })).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator(".composer:visible, .thread-view:visible")).toHaveCount(0);
  await expect(page).toHaveURL(/#\/new\/p-app$/);
  await page.getByRole("group", { name: "Workspace mode" }).getByRole("button", { name: "Chat" }).click();
  await expect(page.locator(".composer")).toBeVisible();
  expect(created).toEqual([]);
});

test("arrow keys walk the tree and reload restores Code and the open file", async ({ page }) => {
  await openExplorer(page, project);
  const folder = row(page, "docs");
  await folder.press("ArrowRight");
  const file = row(page, "docs/guide.md");
  await expect(file).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await expect(file).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(folder).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  await expect(editor(page, "docs/guide.md")).toBeFocused();
  await page.reload();
  await expect(tree(page)).toBeVisible();
  await expect(editor(page, "docs/guide.md")).toContainText("// main");
});

test("the narrow explorer keeps long names and their file extensions legible", async ({ page }) => {
  await openExplorer(page, project);
  await page.setViewportSize({ width: 760, height: 860 });
  await views(page).getByRole("tab", { name: "Explorer" }).click();
  await row(page, "src").click();
  await row(page, "src/auth").click();
  const long = row(page, "src/auth/redirect.test.ts");
  await expect(long.locator(".nm-tail")).toHaveText("test.ts");
  await expect(long).toHaveAttribute("title", "src/auth/redirect.test.ts");
  await expect(views(page).getByRole("tab", { name: "Explorer", selected: true })).toBeVisible();
});

test("Source Control contains a malformed checkout read and retries against scoped changes", async ({ page }) => {
  await openExplorer(page, project);
  await row(page, "README.md").click();
  const tools = code(page).getByRole("complementary", { name: "Source Control" });
  await page.route("**/worktrees/*/diff?*", (route) => route.fulfill({ json: [{ id: "project", path: "/unexpected" }] }), { times: 1 });
  await code(page).getByRole("button", { name: "Source Control" }).click();
  await expect(tools.getByRole("alert")).toContainText("Couldn’t read changes");
  await expect(editor(page, "README.md")).toBeVisible();
  await tools.getByRole("button", { name: "Retry" }).click();
  await expect(tools.getByRole("button", { name: "Unstage src/main.rs" })).toBeVisible();
  await expect(tools.getByRole("button", { name: "Stage scratch.md" })).toBeVisible();
  await expect(tools.locator('button[title="src/auth/token.ts"]')).toContainText("Conflict");
  await tools.locator('button[title="src/auth/login.ts"]').click();
  await expect(code(page).getByRole("group", { name: "Patch" })).toContainText("rename from src/auth/signin.ts");
  await code(page).getByRole("button", { name: "Close diff" }).click();
  await expect(editor(page, "README.md")).toBeVisible();
});

test("Code highlights only the visible pane when a terminal and a tool cross width boundaries", async ({ page }) => {
  await openExplorer(page, project);
  const workbench = code(page);
  const tools = workbench.getByRole("navigation", { name: "Code tools" });
  const explorer = tools.getByRole("button", { name: "Explorer" });
  await page.getByRole("button", { name: "Toggle Terminal" }).click();
  for (const width of [1200, 900, 899, 600, 599]) {
    await page.setViewportSize({ width, height: 760 });
    if (width >= 900) {
      // Compact desktop initially collapses the tool rail. Reopen it before crossing into mobile.
      if (width === 900) {
        await expect(explorer).toHaveAttribute("aria-pressed", "false");
        await explorer.click();
      }
      await expect(explorer).toHaveAttribute("aria-pressed", "true");
    } else {
      await expect(views(page).getByRole("tab", { name: "Terminal", selected: true })).toBeVisible();
    }
    await expect(tree(page)).toHaveCount(width >= 900 ? 1 : 0);
    await expect(workbench.locator(".code-terminal")).toBeVisible();
  }
  await views(page).getByRole("tab", { name: "Explorer" }).click();
  await expect(tree(page)).toBeVisible();
  await expect(workbench.locator(".code-terminal")).toHaveCount(0);
  for (const width of [599, 600, 899, 900]) {
    await page.setViewportSize({ width, height: 760 });
    for (const [name, label] of [["Search", "Search"], ["Source Control", "Changes"], ["Explorer", "Files"]]) {
      if (width < 900) {
        const tabs = workbench.getByRole("tablist", { name: "Workspace tool" });
        const tab = tabs.getByRole("tab", { name: label, exact: true });
        await tab.click();
        await expect(tab).toHaveAttribute("aria-selected", "true");
        await expect(tabs.getByRole("tab", { selected: true })).toHaveCount(1);
      } else {
        const button = tools.getByRole("button", { name, exact: true });
        await button.click();
        await expect(button).toHaveAttribute("aria-pressed", "true");
        await expect(tools.locator('[aria-pressed="true"]')).toHaveCount(1);
      }
      await expect(workbench.getByRole("complementary", { name, exact: true })).toBeVisible();
    }
  }
});

test("open files have one tab stop with arrow, Home, End and Delete navigation", async ({ page }) => {
  await openExplorer(page, project);
  for (const path of ["README.md", "Cargo.toml"]) {
    await row(page, path).dblclick();
    await expect(editor(page, path)).toBeVisible();
  }
  const list = code(page).getByRole("tablist", { name: "Open files" });
  const readme = list.getByRole("tab", { name: "README.md" });
  const cargo = list.getByRole("tab", { name: "Cargo.toml" });
  await expect(list.locator("button:not([tabindex='-1'])")).toHaveCount(1);
  await cargo.focus();
  for (const [key, target] of [["ArrowRight", readme], ["ArrowLeft", cargo], ["Home", readme], ["End", cargo]] as const) {
    await page.keyboard.press(key);
    await expect(target).toBeFocused();
    await expect(target).toHaveAttribute("aria-selected", "true");
    await expect(target).toHaveAttribute("tabindex", "0");
  }
  await page.keyboard.press("Delete");
  await expect(cargo).toHaveCount(0);
  await expect(readme).toBeFocused();
});

test("recent folders show different path endings even when names and prefixes match", async ({ page }) => {
  const shared = "/Users/dev/code/" + "long-parent-".repeat(7);
  await page.route("**/api/projects", async (route) => {
    const response = await route.fetch();
    const [project] = await response.json();
    await route.fulfill({ response, json: ["alpha", "bravo"].map((id) => ({
      ...project, id, name: "Atlas", path: shared + "/" + id + "/atlas",
    })) });
  });
  await page.goto("/#/new");
  await page.reload();
  await page.getByRole("group", { name: "Workspace mode" }).getByRole("button", { name: "Code", exact: true }).click();
  const paths = code(page).getByRole("region", { name: "Recent projects" }).locator("button > bdi");
  await expect(paths).toHaveCount(2, { timeout: 30_000 });
  for (const width of [320, 599, 900, 1440]) {
    await page.setViewportSize({ width, height: 760 });
    await expect(paths).toHaveText([shared + "/alpha/atlas", shared + "/bravo/atlas"]);
    const clipped = await paths.evaluateAll(nodes => nodes.some(node =>
      node.scrollWidth > node.clientWidth + 1 || node.scrollHeight > node.clientHeight + 1 ||
      node.getBoundingClientRect().right > innerWidth));
    expect(clipped).toBe(false);
  }
});
