import { expect, test, type Page } from "@playwright/test";
import {
  THREAD_DONE_FILE,
  attachPageHealth,
  bootMockApp,
  codeRegion,
  editorBox,
  ensureExplorerOpen,
  enterAppCodeWorkspace,
  explorerRow,
  parseRgb,
  switchThemeLive,
} from "./helpers";

async function openFirstMatch(page: Page, query: string, path: string) {
  await page.keyboard.press("ControlOrMeta+p");
  const picker = page.getByRole("dialog", { name: "Quick open" });
  const input = picker.getByRole("combobox", { name: "Quick open" });
  await input.fill(query);
  const first = picker.getByRole("option").first();
  const slash = path.lastIndexOf("/");
  const expectedName = slash > 0 ? `${path.slice(slash + 1)} ${path.slice(0, slash)}` : path;
  await expect(first).toHaveAccessibleName(expectedName);
  await expect(first).toHaveAttribute("aria-selected", "true");
  if (slash > 0) {
    // Nested files show the basename first, followed by the directory.
    await expect(first.locator(".code-picker-name")).toHaveText(path.slice(slash + 1));
    await expect(first.locator(".code-picker-dir")).toHaveText(path.slice(0, slash));
  }
  await input.press("Enter");
  await expect(picker).toHaveCount(0);
}

test.describe("IDE Editor themes, grammars, Explorer inline ops, ContextMenus, Search, and Quick Open", () => {
  test.describe.configure({ timeout: 60_000 });

  test("CM6 reacts to Light/Dark/Dim themes with non-lavender dark selection (IDE-002) and compact Find/Replace (IDE-004)", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done", theme: "light" });
    await enterAppCodeWorkspace(page);
    await ensureExplorerOpen(page);

    // Open a Rust source file with rich syntax tokens.
    await explorerRow(page, "src").click();
    await explorerRow(page, "src/main.rs").click();
    const editor = editorBox(page, "src/main.rs");
    await expect(editor).toBeVisible();

    const cmEditor = codeRegion(page).locator(".code-editor .cm-editor").first();
    await expect(cmEditor).toBeVisible();

    // Light theme background (#ffffff).
    await expect
      .poll(() => cmEditor.evaluate((el) => getComputedStyle(el).backgroundColor))
      .toBe("rgb(255, 255, 255)");

    // Switch live to Dark theme (#0a0a0a) and verify CM6 reconfigures its theme & selection styling.
    await switchThemeLive(page, "dark");
    await expect
      .poll(() => cmEditor.evaluate((el) => getComputedStyle(el).backgroundColor))
      .toBe("rgb(10, 10, 10)");

    // Select all text inside the focused editor and verify dark selection is NOT CM6's light lavender (#d7d4f0).
    await editor.click();
    await page.keyboard.press("ControlOrMeta+a");
    const selectionBg = cmEditor.locator(".cm-selectionBackground").first();
    await expect(selectionBg).toBeVisible();
    const darkSelectionColor = await selectionBg.evaluate(
      (el) => getComputedStyle(el).backgroundColor,
    );
    const [r, g, b, a] = parseRgb(darkSelectionColor);
    expect(darkSelectionColor).not.toBe("rgb(215, 212, 240)");
    // `darkEditorTheme` uses 0.34 selection alpha (distinct from light's 0.24).
    expect(a).toBeGreaterThanOrEqual(0.3);
    // Blue-tinted translucent dark selection (blue channel leads red/green, not bright opaque lavender).
    expect(b).toBeGreaterThan(r);
    expect(r).toBeLessThan(150);
    expect(g).toBeLessThan(200);

    // Switch live to Dim preset (#161616).
    await switchThemeLive(page, "dim");
    await expect
      .poll(() => cmEditor.evaluate((el) => getComputedStyle(el).backgroundColor))
      .toBe("rgb(22, 22, 22)");

    // Cmd/Ctrl+F opens compact Find/Replace panel inside editor bounds without base.css blowout (IDE-004).
    await editor.click();
    await page.keyboard.press("ControlOrMeta+f");
    const searchPanel = cmEditor.locator(".cm-panel.cm-search");
    await expect(searchPanel).toBeVisible();

    const editorRect = await cmEditor.boundingBox();
    const panelRect = await searchPanel.boundingBox();
    expect(editorRect).not.toBeNull();
    expect(panelRect).not.toBeNull();
    expect(panelRect!.width).toBeLessThanOrEqual(editorRect!.width + 1);
    expect(panelRect!.x + panelRect!.width).toBeLessThanOrEqual(
      editorRect!.x + editorRect!.width + 1,
    );

    const findInput = searchPanel.locator("input.cm-textfield").first();
    const inputBox = await findInput.boundingBox();
    expect(inputBox).not.toBeNull();
    expect(inputBox!.height).toBeLessThanOrEqual(34);
    expect(inputBox!.height).toBeGreaterThanOrEqual(24);

    const panelButton = searchPanel.locator("button.cm-button").first();
    const btnBox = await panelButton.boundingBox();
    expect(btnBox).not.toBeNull();
    expect(btnBox!.height).toBeLessThanOrEqual(32);

    await page.keyboard.press("Escape");
    await expect(searchPanel).toHaveCount(0);

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });

  test("extra grammars highlight YAML, TOML, Rust, and TypeScript with accurate status bar metadata", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done", theme: "dark" });
    await enterAppCodeWorkspace(page);
    const explorer = await ensureExplorerOpen(page);
    const statusBar = codeRegion(page).locator(".code-status");

    const countHighlightedSpans = () =>
      codeRegion(page)
        .locator(".code-editor .cm-content")
        .first()
        .evaluate((content) => {
          const baseColor = getComputedStyle(content).color;
          const spans = content.querySelectorAll("span");
          let colored = 0;
          for (const span of spans) {
            if (!span.textContent?.trim()) continue;
            if (getComputedStyle(span).color !== baseColor) colored += 1;
          }
          return colored;
        });

    // 1. TOML (`Cargo.toml`)
    await explorerRow(page, "Cargo.toml").click();
    const tomlEditor = editorBox(page, "Cargo.toml");
    await expect(tomlEditor).toBeVisible();
    await tomlEditor.click();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.insertText('[package]\nname = "orbyn"\nedition = "2024"\n');
    await expect.poll(countHighlightedSpans).toBeGreaterThan(0);
    await expect(statusBar).toContainText("TOML");
    await expect(statusBar).toContainText("UTF-8");
    await expect(statusBar).toContainText("LF");
    await expect(statusBar).toContainText(/Spaces \d|Tabs/);

    // 2. Rust (deep seeded file with 4-space indentation)
    await openFirstMatch(page, THREAD_DONE_FILE, THREAD_DONE_FILE);
    await expect(editorBox(page, THREAD_DONE_FILE)).toBeVisible();
    await expect.poll(countHighlightedSpans).toBeGreaterThan(0);
    await expect(statusBar).toContainText("Rust");
    await expect(statusBar).toContainText("Spaces 4");
    await expect(statusBar).toContainText("LF");
    await expect(statusBar).toContainText("UTF-8");

    // 3. TypeScript (`src/auth/redirect.ts`)
    await explorerRow(page, "src").click();
    await explorerRow(page, "src/auth").click();
    await explorerRow(page, "src/auth/redirect.ts").click();
    await expect(editorBox(page, "src/auth/redirect.ts")).toBeVisible();
    await expect.poll(countHighlightedSpans).toBeGreaterThan(0);
    await expect(statusBar).toContainText("TypeScript");
    await expect(statusBar).toContainText("UTF-8");

    // 4. YAML (create `workflow.yaml` via Explorer inline input and populate YAML content)
    await explorer.getByRole("button", { name: "Checkout root" }).click();
    await explorer.getByRole("button", { name: "New file", exact: true }).click();
    const newFileInput = explorer.locator('input.code-inline-input[aria-label="New file name"]');
    await expect(newFileInput).toBeVisible();
    await newFileInput.fill("workflow.yaml");
    await newFileInput.press("Enter");

    const yamlEditor = editorBox(page, "workflow.yaml");
    await expect(yamlEditor).toBeVisible();
    await yamlEditor.click();
    await page.keyboard.insertText("# CI pipeline\nname: checks\non: push\nretries: 3\nenabled: true\n");
    await expect.poll(countHighlightedSpans).toBeGreaterThan(0);
    await expect(statusBar).toContainText("YAML");
    await expect(statusBar).toContainText("UTF-8");
    await expect(statusBar).toContainText("LF");

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });

  test("Explorer F2 inline rename and Explorer & Editor native ContextMenus work without blocking modals", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done" });
    await enterAppCodeWorkspace(page);
    const explorer = await ensureExplorerOpen(page);

    // 1. Explorer right-click opens native ContextMenu (.native-context-menu) rather than browser menu.
    const scratchRow = explorerRow(page, "scratch.md");
    await expect(scratchRow).toBeVisible();
    await scratchRow.click({ button: "right" });
    const fileMenu = page.locator('[role="menu"].native-context-menu[aria-label="File"]');
    await expect(fileMenu).toBeVisible();
    await expect(fileMenu.getByRole("menuitem", { name: "Rename" })).toBeVisible();
    await expect(fileMenu.getByRole("menuitem", { name: "Delete" })).toBeVisible();
    await expect(fileMenu.getByRole("menuitem", { name: "Copy Relative Path" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(fileMenu).toHaveCount(0);

    // 2. Explorer F2 starts inline rename directly inside the tree (no modal dialog).
    await scratchRow.focus();
    await scratchRow.press("F2");
    await expect(page.locator("dialog[open]")).toHaveCount(0);

    const renameInput = explorer.locator('input.code-inline-input[aria-label="Rename scratch.md"]');
    await expect(renameInput).toBeVisible();
    await expect(renameInput).toBeFocused();
    // Stem selection before `.md` keeps extension intact if user types a new stem or replaces full name.
    const selectionRange = await renameInput.evaluate((el) => ({
      start: (el as HTMLInputElement).selectionStart,
      end: (el as HTMLInputElement).selectionEnd,
    }));
    expect(selectionRange).toEqual({ start: 0, end: "scratch".length });

    await renameInput.fill("notes-renamed.md");
    await renameInput.press("Enter");
    await expect(explorerRow(page, "notes-renamed.md")).toBeVisible();
    await expect(explorerRow(page, "scratch.md")).toHaveCount(0);

    // 3. Editor right-click opens native Editor ContextMenu.
    await explorerRow(page, "README.md").click();
    const readmeEditor = editorBox(page, "README.md");
    await expect(readmeEditor).toBeVisible();
    await codeRegion(page).locator(".code-editor").first().click({ button: "right" });

    const editorMenu = page.locator('[role="menu"].native-context-menu[aria-label="Editor"]');
    await expect(editorMenu).toBeVisible();
    await expect(editorMenu.getByRole("menuitem", { name: "Copy", exact: true })).toBeVisible();
    await expect(editorMenu.getByRole("menuitem", { name: "Find", exact: true })).toBeVisible();
    await expect(
      editorMenu.getByRole("menuitem", { name: "Send Selection to Chat", exact: true }),
    ).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(editorMenu).toHaveCount(0);

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });

  test("Search panel case/regex toggles open matching hit and focus the editor", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done" });
    await enterAppCodeWorkspace(page);

    const code = codeRegion(page);
    await code.getByRole("button", { name: "Search", exact: true }).click();
    const searchPane = code.getByRole("complementary", { name: "Search", exact: true });
    await expect(searchPane).toBeVisible();

    const findInput = searchPane.getByRole("textbox", { name: "Find in files" });
    const matchCaseBtn = searchPane.getByRole("button", { name: "Match case", exact: true });
    const regexBtn = searchPane.getByRole("button", { name: "Use regular expression", exact: true });

    // Case-insensitive search finds `RunState` in fencing Rust file.
    await findInput.fill("runstate");
    await expect(
      searchPane.locator(`.code-search-file[title="${THREAD_DONE_FILE}"]`),
    ).toBeVisible();

    // Enabling Match case filters out lowercase mismatch, then exact case matches again.
    await matchCaseBtn.click();
    await expect(matchCaseBtn).toHaveAttribute("aria-pressed", "true");
    await expect(searchPane.locator(".code-search-file")).toHaveCount(0);

    await findInput.fill("RunState");
    await expect(
      searchPane.locator(`.code-search-file[title="${THREAD_DONE_FILE}"]`),
    ).toBeVisible();

    // Enabling regex supports regex pattern with highlighted `<mark class="code-search-hl">`.
    await regexBtn.click();
    await expect(regexBtn).toHaveAttribute("aria-pressed", "true");
    await findInput.fill("Owner[A-Za-z]+");
    const regexHit = searchPane
      .locator(`.code-search-hit button.code-row[title^="${THREAD_DONE_FILE}:"]`)
      .first();
    await expect(regexHit).toBeVisible();
    await expect(regexHit.locator("mark.code-search-hl").first()).toContainText("OwnerEpoch");

    // Clicking a search hit opens the file and focuses the editor.
    await regexHit.click();
    const targetEditor = editorBox(page, THREAD_DONE_FILE);
    await expect(targetEditor).toBeVisible();
    await expect(targetEditor).toBeFocused();

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });

  test("Quick Open (Cmd/Ctrl+P) fuzzy-jumps directly to a nested file", async ({ page }) => {
    const health = attachPageHealth(page);
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done" });
    await enterAppCodeWorkspace(page);

    await openFirstMatch(page, "sauthred", "src/auth/redirect.ts");

    const targetEditor = editorBox(page, "src/auth/redirect.ts");
    await expect(targetEditor).toBeVisible();
    await expect(targetEditor).toBeFocused();

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });
});
