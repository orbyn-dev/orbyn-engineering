import { expect, test, type Page } from "@playwright/test";

const panel = (page: Page) => page.getByRole("complementary", { name: "Thread context" });

async function openTool(page: Page, tool: string) {
  await panel(page).getByRole("button", { name: "Open a tab" }).click();
  await page.getByRole("menu", { name: "Open a tab" }).getByRole("menuitem", { name: new RegExp(`^${tool}`) }).click();
  await expect(panel(page).getByRole("tablist", { name: "Panel tabs" }).getByRole("tab", { name: tool })).toHaveAttribute("aria-selected", "true");
}

async function openDiffFile(page: Page) {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelOpen: true, projectFolders: true })));
  const patch = ["@@ -0,0 +1,120 @@", ...Array.from({ length: 120 }, (_, index) => `+line ${index + 1}`), ""].join("\n");
  await page.route(/\/api\/threads\/t-done\/diff(?:\?|$)/, (route) => route.fulfill({
    json: [
      { path: "src/first.ts", patch: "@@ -0,0 +1 @@\n+first\n", status: "added", additions: 1, deletions: 0 },
      { path: "src/main.rs", patch, status: "added", additions: 120, deletions: 0 },
    ],
  }));
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  await openTool(page, "Changes");
  const changed = panel(page).getByRole("button", { name: /^Added src\/main\.rs/ });
  await changed.click();
  const main = panel(page).locator(".x2main");
  await main.evaluate((element) => { element.scrollTop = 300; });
  await expect.poll(() => main.evaluate((element) => element.scrollTop)).toBe(300);
  const actions = panel(page).getByRole("button", { name: "Actions for src/main.rs" });
  await actions.click();
  await expect.poll(() => main.evaluate((element) => element.scrollTop)).toBe(300);
  await page.getByRole("menuitem", { name: "Open in tab" }).click();
  await expect(panel(page).getByRole("region", { name: "Read src/main.rs" })).toBeVisible();
  return { changed, main };
}

test("panel-workflow: recover the diff and file after checking Terminal and Browser", async ({ page }) => {
  const { changed, main } = await openDiffFile(page);
  await openTool(page, "Terminal");
  await expect(panel(page).locator(".terminal-drawer-body")).toBeVisible();
  await openTool(page, "Browser");
  await expect(panel(page).getByLabel("Search or enter URL")).toBeVisible();
  await openTool(page, "Changes");
  await expect(changed).toHaveAttribute("aria-current", "true");
  await expect.poll(() => main.evaluate((element) => element.scrollTop)).toBe(300);
  // Jump from the last match back to the first. The sticky toolbar must not cover it.
  const filter = panel(page).getByRole("searchbox", { name: "Filter files" });
  await filter.press("Control+f");
  const find = panel(page).getByRole("searchbox", { name: "Find in diff" });
  await find.fill("line ");
  await find.press("ArrowUp");
  await expect(panel(page).locator("mark[aria-current]")).toHaveText("line");
  await expect.poll(() => main.evaluate((node) => node.scrollTop)).toBeGreaterThan(300);
  await find.press("ArrowDown");
  await expect.poll(() => main.evaluate((node) => {
    const match = node.querySelector("mark[aria-current]")?.getBoundingClientRect();
    const header = node.querySelector(".fh2")?.getBoundingClientRect();
    return match && header ? match.top - header.bottom : -1;
  })).toBeGreaterThanOrEqual(0);
  await find.press("Escape");
  const plus = panel(page).getByRole("button", { name: "Open a tab" });
  // Files in Chat are read-only. Unsaved state belongs to the Code editor.
  await expect(plus).not.toHaveAccessibleDescription(/Attention needed/);
  await plus.press("Enter");
  const file = page.getByRole("menuitem", { name: /main\.rs/ });
  await expect(file).toContainText("Open");
  await file.press("Enter");
  await expect(panel(page).getByRole("tab", { name: "main.rs" })).toHaveAttribute("aria-selected", "true");
  await expect(panel(page).getByRole("region", { name: "Read src/main.rs" })).toBeVisible();
});

test("panel-workflow: Edit in Code keeps the draft across workspace changes and cancelled close", async ({ page }) => {
  await openDiffFile(page);
  const mode = page.getByRole("group", { name: "Workspace mode" });
  const code = page.getByRole("region", { name: "Code workspace" });
  const editor = code.getByRole("textbox", { name: "src/main.rs", exact: true });
  await expect(panel(page).getByRole("region", { name: "Read src/main.rs" })).toBeVisible();
  await panel(page).getByRole("button", { name: "Edit in Code" }).click();
  await editor.press("Control+a");
  await page.keyboard.insertText("unsaved draft");
  const dirty = code.getByRole("button", { name: "Close src/main.rs, unsaved changes" });
  await expect(dirty).toBeVisible();
  await mode.getByRole("button", { name: "Chat", exact: true }).click();
  await expect(panel(page).getByRole("button", { name: "Edit in Code" })).toBeVisible();
  await openTool(page, "Terminal");
  await expect(panel(page).locator(".terminal-drawer-body")).toBeVisible();
  await openTool(page, "Browser");
  await expect(panel(page).getByLabel("Search or enter URL")).toBeVisible();
  await mode.getByRole("button", { name: "Code", exact: true }).click();
  await expect(editor).toContainText("unsaved draft");
  await expect(dirty).toBeVisible();
  await code.getByRole("tab", { name: "main.rs" }).press("Delete");
  const dialog = page.getByRole("dialog", { name: "Save main.rs before closing?" });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(editor).toContainText("unsaved draft");
  await expect(dirty).toBeVisible();
});

const themes = [
  ["light", { theme: "light" }],
  ["dark", { theme: "dark", darkPreset: null }],
  ["dim", { theme: "dark", darkPreset: "dim" }],
] as const;

for (const [name, theme] of themes) {
  test(`panel-workflow: labelled tabs and long paths across all panel widths (${name})`, async ({ page }, info) => {
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.addInitScript((prefs) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ ...prefs, panelOpen: true, projectFolders: true })), theme);
    await page.route(/\/api\/threads\/t-done\/diff(?:\?|$)/, (route) => route.fulfill({
      json: ["src/auth/flows/redirect.ts", "tests/integration/fixtures/auth/redirect.ts"].map((path) => ({
        path, patch: "@@ -1 +1 @@\n-return next;\n+return safePath(next);\n", status: "modified", additions: 1, deletions: 1,
      })),
    }));
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    const context = panel(page);
    const capture = async (state: string) => {
      await expect(page.getByRole("group", { name: "Chats grouped by project" })).toHaveCount(0);
      const path = info.outputPath(`${name}-${state}.png`);
      await context.screenshot({ path, animations: "disabled" });
      await info.attach(`${name}-${state}`, { path, contentType: "image/png" });
    };
    await expect(context.getByRole("heading", { name: "No open tabs" })).toBeVisible();
    await capture("empty");
    for (const tool of ["Terminal", "Tools", "Activity", "Review", "Browser", "Changes"]) await openTool(page, tool);
    await expect(context.getByRole("group", { name: "Patch" })).toBeVisible();
    const handle = context.getByRole("separator", { name: "Resize panel" });
    for (const width of [320, 380, 520, 720]) {
      const box = await handle.boundingBox();
      const bounds = await context.boundingBox();
      if (!box || !bounds) throw new Error("Missing panel resize handle");
      const y = box.y + box.height / 2;
      await page.mouse.move(box.x + box.width / 2, y);
      await page.mouse.down();
      await page.mouse.move(bounds.x + bounds.width - width, y, { steps: 4 });
      await page.mouse.up();
      await expect.poll(() => context.evaluate((node) => Math.round(node.getBoundingClientRect().width))).toBe(width);
      await expect(context.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
      if (width === 380) {
        const label = context.getByRole("tab", { name: "Changes" }).locator(".ctx-tab-label");
        await expect.poll(() => label.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(0);
      }
      await capture(String(width));
      if (width === 380) {
        const button = context.getByRole("button", { name: "Open a tab" });
        await button.click();
        await expect(page.getByRole("menu", { name: "Open a tab" })).toBeVisible();
        await capture("add");
        await page.keyboard.press("Escape");
        await expect(button).toBeFocused();
      }
    }
    await openTool(page, "Browser");
    await page.context().setOffline(true);
    await expect(context.getByText("You’re offline", { exact: true })).toBeVisible();
    await capture("offline");
  });
}

for (const [mode, width] of [["overlay", 1000], ["sheet", 390]] as const) {
  test(`panel-workflow: ${mode} returns keyboard focus to the thread`, async ({ page }) => {
    await page.setViewportSize({ width, height: 844 });
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    const toggle = page.getByRole("button", { name: "Show side panel", exact: true });
    await toggle.press("Enter");
    await expect(panel(page)).toHaveAttribute("data-mode", mode);
    const plus = panel(page).getByRole("button", { name: "Open a tab" });
    if (mode === "sheet") {
      await expect(panel(page).getByRole("heading", { level: 1 })).toBeFocused();
      await page.keyboard.press("Tab");
      await expect(plus).toBeFocused();
    }
    await plus.press("Enter");
    await expect(page.getByRole("menu", { name: "Open a tab" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(plus).toBeFocused();
    if (mode === "sheet") {
      await expect(panel(page).getByRole("separator", { name: "Resize panel" })).toHaveCount(0);
      await panel(page).getByRole("button", { name: "Close side panel" }).press("Enter");
    } else {
      await page.keyboard.press("Escape");
    }
    await expect(panel(page)).toBeHidden();
    await expect(toggle).toBeFocused();
  });
}

for (const [platform, modifier, shortcut] of [["MacIntel", "Meta", "⌘⇧D"], ["Win32", "Control", "Ctrl+Shift+D"]] as const) {
  test(`panel-workflow: launcher and maximise shortcuts under ${platform} keyboard emulation`, async ({ page }) => {
    await page.setViewportSize({ width: 1500, height: 900 });
    await page.addInitScript((value) => Object.defineProperty(navigator, "platform", { value }), platform);
    // The dev mock has only a subset of orbynd's built-in keymap. Use the panel rules from settings/keybindings.rs.
    await page.route("**/api/keybindings", (route) => route.fulfill({ json: {
      path: "keybindings.json", issues: [], conflicts: [],
      rules: [
        { key: "mod+t", command: "rightPanel.new", when: "rightPanelOpen && !terminalFocus", remove: false },
        { key: "mod+alt+shift+b", command: "rightPanel.maximize", when: "rightPanelOpen && !terminalFocus", remove: false },
        { key: "mod+shift+d", command: "diff.toggle", when: "!terminalFocus && !dialogOpen", remove: false },
      ],
    } }));
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    await page.getByRole("button", { name: "Show side panel" }).click();
    await expect(panel(page)).toHaveAttribute("data-mode", "docked");
    await page.keyboard.press(`${modifier}+t`);
    const changes = page.getByRole("menuitem", { name: /^Changes/ });
    await expect(changes.locator(".menu-shortcut")).toHaveText(shortcut);
    await changes.press("Enter");
    await expect(panel(page).getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press(`${modifier}+Alt+Shift+b`);
    await expect(panel(page)).toHaveAttribute("data-maximized", "true");
    await panel(page).getByRole("tab", { name: "Changes" }).click({ button: "right" });
    await expect(page.getByRole("menuitem", { name: "Restore" })).toBeVisible();
    await page.keyboard.press("Escape");
    await page.keyboard.press(`${modifier}+Alt+Shift+b`);
    await expect(panel(page)).not.toHaveAttribute("data-maximized", "true");
    await expect(panel(page).getByRole("separator", { name: "Resize panel" })).toBeVisible();
  });
}

test("Git actions stay anchored when opened during docked panel dismissal", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelOpen: true })));
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  await expect(panel(page)).toHaveAttribute("data-mode", "docked");
  const git = page.getByRole("button", { name: "Git", exact: true });
  const menu = page.getByRole("menu", { name: "Git actions" });
  const toggle = page.getByRole("button", { name: "Show side panel" });
  // One browser turn avoids a round trip that can outlast the closing animation.
  const duringExit = await git.evaluate(async (button, control) => {
    if (!(button instanceof HTMLButtonElement) || !(control instanceof HTMLButtonElement)) throw new Error("Expected header buttons");
    control.focus();
    control.click();
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    control.focus();
    const exiting = !!document.querySelector(".context[data-closing]");
    button.click();
    return exiting;
  }, await toggle.elementHandle());
  expect(duringExit).toBe(true);
  await expect(page.locator(".context[data-closing]")).toHaveCount(0);
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Commit", exact: true })).toBeFocused();
  await expect.poll(async () => {
    const [anchor, popup] = await Promise.all([git.boundingBox(), menu.boundingBox()]);
    return anchor && popup && popup.x <= anchor.x + 1 && popup.x + popup.width >= anchor.x + anchor.width - 1;
  }).toBe(true);
  await page.setViewportSize({ width: 1300, height: 900 });
  await expect(menu).toBeHidden();
  await expect(git).toBeFocused();
});

test("a narrow terminal panel keeps the wrapped menu above the output", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelOpen: true })));
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  await openTool(page, "Terminal");
  const drawer = panel(page).locator(".terminal-drawer-body");
  await drawer.getByRole("button", { name: "New terminal", exact: true }).click();
  await expect(drawer.getByRole("tab", { selected: true })).toBeVisible();
  const menu = drawer.getByRole("button", { name: "Terminal menu" });
  await page.screenshot({ path: test.info().outputPath("terminal.png") });
  await expect.poll(() => drawer.evaluate((body) => {
    const tab = body.querySelector('.term-head [role="tab"][aria-selected="true"]')!.getBoundingClientRect();
    const menu = body.querySelector('[aria-label="Terminal menu"]')!.getBoundingClientRect();
    const output = body.querySelector(".terminal-splits")!.getBoundingClientRect();
    return menu.top >= tab.bottom && menu.bottom <= output.top;
  })).toBe(true);
  await menu.click();
  await expect(page.getByRole("menuitemcheckbox", { name: "Watch only" })).toBeVisible();
});
