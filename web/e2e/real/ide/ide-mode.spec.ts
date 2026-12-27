import { expect, test } from "@playwright/test";
import { openExplorer, send, settled, startProject, threadIdOf, type Service } from "../service";

test.describe("Chat and integrated Code", () => {
  let service: Service;
  let projectId = "";

  test.beforeAll(async () => {
    ({ service, projectId } = await startProject({ fakeEngines: true }));
  });

  test.afterAll(async () => {
    await service?.stop();
  });

  test("Code opens README.md with the chat dock hidden and returns to the same chat without reloading at wide and narrow widths", async ({ page }) => {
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

    const explorer = await openExplorer(page, service.repo);
    const stage = page.getByRole("region", { name: "Code workspace" });
    const toolbar = stage.getByRole("navigation", { name: "Code tools" });
    await expect(toolbar).toBeVisible();
    await expect(toolbar).not.toContainText("⌘");
    await expect(toolbar).not.toContainText("Ctrl");
    await expect(toolbar.locator("kbd")).toHaveCount(0);
    const overflow = () => page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
    expect(await overflow()).toBe(false);

    await page.getByRole("button", { name: "Hide Chat pane" }).click();
    const dock = page.locator(".ide-thread-pane");
    await explorer.locator('.code-row[title="README.md"]').click();
    const editorTab = stage.getByRole("tab", { name: "README.md" });
    await expect(editorTab).toHaveAttribute("aria-selected", "true");
    const editor = stage.getByRole("textbox", { name: "README.md" });
    await expect(editor).toContainText("# Repo");
    await expect(dock).toHaveAttribute("inert", "");
    await expect(dock).toBeHidden();
    await expect(page.locator(".composer:visible, .transcript:visible")).toHaveCount(0);
    await expect(page).toHaveURL(new RegExp("#/threads/" + threadId + "$"));
    expect(
      await page.evaluate(() => {
        const win = (window as unknown as { __ideStayLive?: boolean }).__ideStayLive === true;
        const main = (document.querySelector("main") as unknown as { __ideMainNode?: boolean } | null)?.__ideMainNode === true;
        return win && main;
      }),
    ).toBe(true);

    await page.setViewportSize({ width: 760, height: 860 });
    await expect(stage.locator(".code-grid")).toHaveAttribute("data-narrow", "true");
    const tabs = page.getByRole("tablist", { name: "Code workspace views" });
    await tabs.getByRole("tab", { name: "Explorer" }).click();
    await expect(explorer).toBeVisible();
    await tabs.getByRole("tab", { name: "Editor" }).click();
    await expect(editor).toBeVisible();
    const terminal = tabs.getByRole("tab", { name: "Terminal" });
    await expect(terminal).toBeVisible();
    await expect(terminal).toBeDisabled();
    await expect(dock).toHaveAttribute("inert", "");
    await expect(dock).toBeHidden();
    await expect(page.locator(".composer:visible, .transcript:visible")).toHaveCount(0);
    expect(await overflow()).toBe(false);

    await group.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(stage).toHaveCount(0);
    await expect(group.getByRole("button", { name: "Chat", exact: true })).toHaveAttribute("aria-pressed", "true");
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

test.describe("Chat and native Code (ORBYN_IDE_MODE=1)", () => {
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

  test("native Code hides the chat and returns the selection to its draft without reloading", async ({ page }) => {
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
    await group.getByRole("button", { name: "Code", exact: true }).click();

    const back = page.getByRole("button", { name: "Return to Chat", exact: true });
    await expect(back).toBeVisible();
    await expect(page.locator(".thread-view, .composer, .transcript, .code-workspace")).toHaveCount(0);
    expect(
      await page.evaluate(() => (window as unknown as { __ideStayLive?: boolean }).__ideStayLive),
    ).toBe(true);

    // Send a native selection while the web conversation is unmounted.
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

    await back.click();
    await expect(group.getByRole("button", { name: "Chat", exact: true })).toHaveAttribute("aria-pressed", "true");
    await expect(page).toHaveURL(new RegExp("#/threads/" + threadId + "$"));
    const chipList = page.getByRole("list", { name: "Context chips", exact: true });
    await expect(chipList).toBeVisible({ timeout: 15_000 });
    await expect(chipList).toContainText("src/rounding.rs");

    await expect(page.locator("main")).toContainText("hello from ade");
    expect(
      await page.evaluate(() => (window as unknown as { __ideStayLive?: boolean }).__ideStayLive),
    ).toBe(true);
  });
});
