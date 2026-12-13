import { expect, test, type Page } from "@playwright/test";

/** The left explorer, against the mock service: the same three reads as the real one. */
const tree = (page: Page) => page.getByRole("tree", { name: "Projects, worktrees and files" });
const row = (page: Page, name: string | RegExp) => tree(page).getByRole("treeitem", { name }).first();

test.beforeEach(async ({ page }) => {
  await page.goto("/__mock/scenario/default");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/#/threads/t-done");
  await page.getByRole("button", { name: "Toggle project files" }).click();
  await expect(tree(page)).toBeVisible();
});

test("the Files view lists the thread's project and unfolds its own worktree, and the Files tab is gone from the panel", async ({ page }) => {
  await expect(row(page, /^main/)).toHaveAttribute("aria-expanded", "true");
  await expect(row(page, /^README\.md/)).toBeVisible();
  await expect(row(page, /^approval-timeout/)).toHaveAttribute("aria-expanded", "false");
  await page.getByRole("button", { name: "Show side panel" }).click();
  await page.getByRole("button", { name: "Open a tab" }).click();
  await expect(page.getByRole("menuitem", { name: "Files" })).toHaveCount(0);
});

test("a folder is read when it is unfolded, and a file opens as an icon-only tab named by its file", async ({ page }) => {
  const reads: string[] = [];
  page.on("request", (request) => {
    if (request.url().includes("/worktrees/")) reads.push(request.url());
  });
  await row(page, /^src/).click();
  await expect(row(page, /^main\.rs/)).toBeVisible();
  expect(reads.filter((url) => url.includes("path=src"))).toHaveLength(1);
  await row(page, /^main\.rs/).click();
  const open = page.getByRole("tab", { name: "main.rs" });
  await expect(open).toHaveAttribute("aria-selected", "true");
  await expect(open).toHaveText("");
  await expect(page.locator(".ctx-title b")).toHaveText("main.rs");
  await expect(row(page, /^main\.rs/)).toHaveAttribute("aria-selected", "true");
  // The tab closes like any other, and a closed file is gone.
  await page.getByRole("button", { name: "Open a tab" }).click();
  await page.getByRole("menuitem", { name: "Tools" }).click();
  await open.click();
  await page.getByRole("button", { name: "Tab menu" }).click();
  await page.getByRole("menuitem", { name: "Close tab" }).click();
  await expect(page.getByRole("tab", { name: "main.rs" })).toHaveCount(0);
});

test("another worktree is read-only: its row says so and its file opens with a banner and a way to start a thread there", async ({ page }) => {
  await row(page, /^approval-timeout/).click();
  await expect(row(page, /^approval-timeout/).getByText("Read-only")).toBeVisible();
  // Its own copy of the files is read when it unfolds: wait for it before taking the last one.
  await expect(tree(page).getByRole("treeitem", { name: /^README\.md/ })).not.toHaveCount(1);
  await tree(page).getByRole("treeitem", { name: /^README\.md/ }).last().click();
  await expect(page.getByText("Read-only · not this thread’s worktree.")).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Read README.md" })).toHaveValue(/\/\/ approval-timeout/);
  await page.getByRole("button", { name: "Start a thread here" }).click();
  await expect(page).toHaveURL(/#\/new\/p-app$/);
});

test("a missing worktree is muted and says Missing, and its tab says so; a locked one says Locked and reads with its own banner", async ({ page }) => {
  const gone = row(page, /^feat\/gone/);
  await expect(gone).toContainText("Missing");
  await expect(gone).not.toHaveAttribute("aria-expanded");
  await gone.click();
  await expect(page.getByText("This worktree is missing from disk.")).toBeVisible();
  await expect(page.getByText("Nothing to browse")).toBeVisible();
  await row(page, /^feat\/locked/).click();
  await expect(row(page, /^feat\/locked/)).toContainText("Locked");
  // Its own copy of the files is read when it unfolds: wait for it before taking the last one.
  await expect(tree(page).getByRole("treeitem", { name: /^README\.md/ })).not.toHaveCount(1);
  await tree(page).getByRole("treeitem", { name: /^README\.md/ }).last().click();
  await expect(page.getByText("This worktree is locked. Files open read-only.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Start a thread here" })).toHaveCount(0);
});

test("change letters: a conflict is a bold neutral ! on a tinted row, a deleted file is struck through, a folder shows no letter", async ({ page }) => {
  await row(page, /^src/).click();
  await row(page, /^auth/).click();
  const bang = row(page, /^token\.ts/).getByText("!");
  await expect(bang).toBeVisible();
  expect(await bang.evaluate((node) => getComputedStyle(node).fontWeight)).toBe("700");
  expect(await row(page, /^legacy\.ts/).locator(".nm").evaluate((node) => getComputedStyle(node).textDecorationLine)).toBe("line-through");
  await expect(row(page, /^legacy\.ts/)).toContainText("D");
  await expect(row(page, /^login\.ts/)).toContainText("R");
  await expect(row(page, /^src/)).not.toContainText(/[MADRU!]$/);
});

test("a project that is not a Git repository is one folder: its files sit directly under it, with no worktrees", async ({ page }) => {
  await row(page, /^vendor-sdk/).click();
  await expect(row(page, /^index\.html/)).toBeVisible();
  await expect(tree(page).getByRole("treeitem", { name: "Worktrees" })).toHaveCount(1);
});

test("a large folder shows 200 children and a row for the rest", async ({ page }) => {
  await row(page, /^src/).click();
  await row(page, /^generated/).click();
  // Only the rows on screen are in the page, whatever the folder holds.
  await expect(row(page, /^file-000/)).toBeVisible();
  expect(await tree(page).getByRole("treeitem").count()).toBeLessThan(80);
  const scroll = () => tree(page).evaluate((element) => { element.parentElement!.scrollTop = element.parentElement!.scrollHeight; });
  await scroll();
  await expect(tree(page).getByText("Show 60 more")).toBeVisible();
  await tree(page).getByText("Show 60 more").click();
  await scroll();
  await expect(row(page, /^file-259/)).toBeVisible();
  await expect(tree(page).getByText(/Show \d+ more/)).toHaveCount(0);
});

test("a folder the service cut ends in one quiet row, 1,000 of 3,482 shown, with no filter hint", async ({ page }) => {
  await row(page, /^src/).click();
  await row(page, /^renders/).click();
  const scroll = () => tree(page).evaluate((element) => { element.parentElement!.scrollTop = element.parentElement!.scrollHeight; });
  for (let page_ = 0; page_ < 4; page_ += 1) {
    await scroll();
    await tree(page).getByText(/Show \d+ more/).click();
  }
  await scroll();
  const capped = tree(page).getByRole("treeitem", { name: "1,000 of 3,482 shown" });
  await expect(capped).toBeVisible();
  await expect(capped).toHaveAttribute("aria-disabled", "true");
});

test("with no thread open a file opens as a read-only tab beside the new-thread composer, and the page is the composer", async ({ page }) => {
  await page.goto("/#/");
  await expect(tree(page)).toBeVisible();
  await row(page, /^orbyn-engineering-app/).click();
  // No worktree is marked as the thread's.
  await expect(tree(page).getByRole("img", { name: "Current worktree" })).toHaveCount(0);
  await row(page, /^main/).click();
  await row(page, /^README\.md/).click();
  const panel = page.getByRole("complementary", { name: "Files" });
  await expect(panel.getByText("Read-only · no thread is open")).toBeVisible();
  await expect(panel.getByRole("textbox", { name: "Read README.md" })).toHaveValue(/\/\/ main/);
  await expect(panel.getByRole("tab")).toHaveCount(1);
  await expect(panel.getByRole("tab", { name: "README.md" })).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".ctx-title b")).toHaveText("README.md");
  // The only text field in the panel is the file itself, which cannot be typed in.
  await expect(panel.getByRole("textbox")).toHaveCount(1);
  await expect(panel.getByRole("textbox", { name: "Read README.md" })).toHaveAttribute("readonly", "");
  // The page beside it is still the composer for a thread that does not exist yet, and the route has not changed.
  await expect(page.getByRole("textbox").first()).toBeVisible();
  await expect(page).toHaveURL(/#\/$/);
  await panel.getByRole("button", { name: "Close side panel" }).click();
  await expect(panel).toHaveCount(0);
});

test("the arrow keys walk the tree, and the last view is remembered across a reload", async ({ page }) => {
  await row(page, /^docs/).focus();
  await page.keyboard.press("ArrowRight");
  await expect(row(page, /^docs/)).toHaveAttribute("aria-expanded", "true");
  await page.keyboard.press("ArrowRight");
  await expect(row(page, /^guide\.md/)).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("tab", { name: "guide.md", selected: true })).toBeFocused();
  await page.reload();
  await expect(tree(page)).toBeVisible();
  await expect(page.getByRole("button", { name: "Toggle project files" })).toHaveAttribute("aria-pressed", "true");
});

test("at the minimum width the files toggle is an icon button and file names shorten in the middle", async ({ page }) => {
  await page.evaluate(() => {
    const prefs = JSON.parse(localStorage.getItem("orbyn.prefs.v1") ?? "{}");
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ ...prefs, sidebarWidth: 180 }));
  });
  await page.reload();
  await expect(tree(page)).toBeVisible();
  await expect(page.getByRole("button", { name: "Toggle project files" })).toHaveText("");
  await row(page, /^src/).click();
  await row(page, /^auth/).click();
  const long = row(page, /^redirect\.test\.ts/);
  await expect(long).toBeVisible();
  await expect(long).toHaveAttribute("title", "redirect.test.ts");
});
