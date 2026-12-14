import { expect, test } from "@playwright/test";
import { send, settled, startProject, threadIdOf, type Service } from "../service";

test.describe("ADE <-> IDE mode (integrated built-in workspace)", () => {
  let service: Service;
  let projectId = "";

  test.beforeAll(async () => {
    ({ service, projectId } = await startProject({ fakeEngines: true }));
  });

  test.afterAll(async () => {
    await service?.stop();
  });

  test("opens integrated IDE workspace immediately, opens README.md in editor, preserves live thread without reload, and has zero overflow at wide and narrow widths", async ({ page }) => {
    test.setTimeout(90_000);
    await page.setViewportSize({ width: 1500, height: 900 });
    await page.goto(`${service.page}#/new/${projectId}`);

    await send(page, "hello from integrated ade");
    await expect(page).toHaveURL(/#\/threads\//, { timeout: 30_000 });
    const threadId = threadIdOf(page);
    await settled(service, threadId);

    // Stamp both window and <main> DOM node so any page reload or <main> remount is caught.
    await page.evaluate(() => {
      (window as unknown as { __ideStayLive?: boolean }).__ideStayLive = true;
      const main = document.querySelector("main");
      if (main) (main as unknown as { __ideMainNode?: boolean }).__ideMainNode = true;
    });

    const group = page.getByRole("group", { name: "Workspace mode" });
    await expect(group).toBeVisible({ timeout: 30_000 });
    await expect(group).not.toContainText("⌘");

    await group.getByRole("button", { name: "IDE", exact: true }).click();

    const stage = page.locator(".ide-stage");
    await expect(stage).toHaveAttribute("data-ide-active", "true");
    await expect(page.locator(".ide-fallback-notice")).toHaveCount(0);

    // Verify no inline shortcut hints inside IDE toolbar or mode switch buttons.
    const toolbar = page.getByRole("toolbar", { name: "IDE workspace panes" });
    await expect(toolbar).toBeVisible();
    await expect(toolbar).not.toContainText("⌘");
    await expect(toolbar).not.toContainText("Ctrl");
    await expect(toolbar.locator("kbd")).toHaveCount(0);

    // Verify zero horizontal overflow at 1500px wide.
    const wideOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth > window.innerWidth,
    );
    expect(wideOverflow).toBe(false);

    // Open README.md from the integrated Explorer and verify it renders in the center Editor tab.
    const explorerPane = page.locator(".ide-explorer-pane");
    await expect(explorerPane).toBeVisible();
    const readmeRow = explorerPane.getByRole("treeitem", { name: "README.md" }).first();
    await expect(readmeRow).toBeVisible({ timeout: 15_000 });
    await readmeRow.click();

    const editorTab = page.locator(".ide-tabbar").getByRole("tab", { name: "README.md" });
    await expect(editorTab).toBeVisible({ timeout: 15_000 });
    await expect(editorTab).toHaveAttribute("aria-selected", "true");
    await expect(page.locator(".ide-editor-body")).toContainText("Repo", { timeout: 15_000 });

    // Verify live thread content and <main> node identity survived ADE -> IDE.
    await expect(page.locator(".ide-thread-pane")).toContainText("hello from integrated ade");
    expect(
      await page.evaluate(() => {
        const win = (window as unknown as { __ideStayLive?: boolean }).__ideStayLive === true;
        const main = (document.querySelector("main") as unknown as { __ideMainNode?: boolean } | null)?.__ideMainNode === true;
        return win && main;
      }),
    ).toBe(true);

    // Verify narrow layout at 760px has 4-tab switcher and zero horizontal overflow.
    await page.setViewportSize({ width: 760, height: 860 });
    await expect(stage).toHaveAttribute("data-ide-narrow", "true");
    const narrowTabs = page.getByRole("tablist", { name: "IDE panes" });
    await expect(narrowTabs.getByRole("tab", { name: "Explorer" })).toBeVisible();
    await expect(narrowTabs.getByRole("tab", { name: "Editor" })).toBeVisible();
    await expect(narrowTabs.getByRole("tab", { name: "Terminal" })).toBeVisible();
    await expect(narrowTabs.getByRole("tab", { name: "Thread" })).toBeVisible();

    const narrowOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth > window.innerWidth,
    );
    expect(narrowOverflow).toBe(false);

    // Return to ADE and verify <main> identity and thread content survive IDE -> ADE without reload.
    await group.getByRole("button", { name: "ADE", exact: true }).click();
    await expect(stage).toHaveAttribute("data-ide-active", "false");
    await expect(group.getByRole("button", { name: "ADE", exact: true })).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("main")).toContainText("hello from integrated ade");
    expect(
      await page.evaluate(() => {
        const win = (window as unknown as { __ideStayLive?: boolean }).__ideStayLive === true;
        const main = (document.querySelector("main") as unknown as { __ideMainNode?: boolean } | null)?.__ideMainNode === true;
        return win && main;
      }),
    ).toBe(true);
  });
});

test.describe("ADE <-> IDE mode (ORBYN_IDE_MODE=1)", () => {
  let service: Service;
  let projectId = "";

  test.beforeAll(async () => {
    ({ service, projectId } = await startProject({
      fakeEngines: true,
      env: { ORBYN_IDE_MODE: "1" },
    }));
  });

  test.afterAll(async () => {
    await service?.stop();
  });

  test("switches to docked live thread without reload, receives selection handoff chip, and expands back to ADE", async ({ page }) => {
    test.setTimeout(90_000);
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto(`${service.page}#/new/${projectId}`);

    await send(page, "hello from ade");
    await expect(page).toHaveURL(/#\/threads\//, { timeout: 30_000 });
    const threadId = threadIdOf(page);
    await settled(service, threadId);

    // Stamp the window so any full page reload would clear it.
    await page.evaluate(() => {
      (window as unknown as { __ideStayLive?: boolean }).__ideStayLive = true;
    });

    const group = page.getByRole("group", { name: "Workspace mode" });
    await expect(group).toBeVisible();
    await group.getByRole("button", { name: "IDE", exact: true }).click();

    const shell = page.locator(".shell");
    await expect(shell).toHaveAttribute("data-ide-dock", "true");
    expect(
      await page.evaluate(() => (window as unknown as { __ideStayLive?: boolean }).__ideStayLive),
    ).toBe(true);

    // Handoff a code selection from the IDE shell into the live docked thread.
    await service.api("POST", "/api/ide/handoff", {
      thread_id: threadId,
      project_id: projectId,
      path: "src/rounding.rs",
      line: 42,
      end_line: 48,
      excerpt: "pub fn round_half_even(x: f64) -> f64 { x.round() }",
      language: "rust",
      diagnostic: "check negative zero handling",
      prompt: null,
    });

    const chipList = page.getByRole("list", { name: "Context chips", exact: true });
    await expect(chipList).toBeVisible({ timeout: 15_000 });
    await expect(chipList).toContainText("src/rounding.rs");

    // Expand back to ADE mode without reloading.
    await page.getByRole("button", { name: "Expand to ADE", exact: true }).click();
    await expect(shell).not.toHaveAttribute("data-ide-dock", "true");
    await expect(group.getByRole("button", { name: "ADE", exact: true })).toHaveAttribute("aria-pressed", "true");
    expect(
      await page.evaluate(() => (window as unknown as { __ideStayLive?: boolean }).__ideStayLive),
    ).toBe(true);
  });
});
