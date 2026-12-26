import { expect, type Page } from "@playwright/test";

/**
 * Waits for any slide animation on `.context[data-moves]` or `.drawer[data-moves]` to finish so callers measuring
 * bounds right after opening do not read mid-transition coordinates.
 */
async function waitForContextSettled(page: Page) {
  await page.evaluate(async () => {
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    const targets = document.querySelectorAll<HTMLElement>(".context[data-moves], .drawer[data-moves]");
    await Promise.all(
      [...targets].flatMap((el) => el.getAnimations({ subtree: false }).map((a) => a.finished.catch(() => undefined))),
    );
  });
}

/**
 * Opens Details inside Activity in the right panel and returns its Thread details group.
 */
export async function openDetails(page: Page) {
  const card = page.getByRole("group", { name: "Thread details" });
  if (!(await card.isVisible())) {
    const menu = page.getByRole("button", { name: "Thread menu", exact: true });
    // A freshly started dev server compiles the page on its first load.
    await expect(menu).toBeVisible({ timeout: 30_000 });
    await menu.click();
    await page.getByRole("menuitem", { name: "Details", exact: true }).click();
  }
  await expect(card).toBeVisible();
  await waitForContextSettled(page);
  return card;
}

/**
 * Toggles the thread's Terminal drawer from the thread header's Thread menu.
 */
export async function toggleTerminal(page: Page) {
  const menu = page.getByRole("button", { name: "Thread menu", exact: true });
  // A freshly started dev server compiles the page on its first load.
  await expect(menu).toBeVisible({ timeout: 30_000 });
  await menu.click();
  await page.getByRole("menuitem", { name: "Terminal", exact: true }).click();
  await waitForContextSettled(page);
}

/** Open the project's folder in Code and return its Explorer pane. */
export async function openExplorer(page: Page, projectPath: string) {
  const modes = page.getByRole("group", { name: "Workspace mode" });
  const code = page.getByRole("region", { name: "Code workspace" });
  if (!(await code.isVisible())) await modes.getByRole("button", { name: "Code", exact: true }).click();
  const current = page.locator('.code-checkout-pill[aria-haspopup="dialog"]');
  const recent = page.getByRole("button").filter({ has: page.getByText(projectPath, { exact: true }) });
  await expect(current.or(recent).first()).toBeVisible({ timeout: 30_000 });
  if (await current.isVisible()) {
    if (await current.getAttribute("title") !== projectPath) {
      await current.click();
      await page.getByRole("dialog", { name: "Switch folder or checkout" }).getByRole("button", { name: /Switch folder/ }).click();
      await recent.click();
    }
  } else {
    await recent.click();
  }
  await expect(current).toHaveAttribute("title", projectPath);
  const toggle = code.getByRole("button", { name: "Explorer", exact: true });
  await expect(toggle).toBeVisible();
  if (await toggle.getAttribute("aria-pressed") !== "true") await toggle.click();
  const explorer = code.getByRole("complementary", { name: "Explorer", exact: true });
  await expect(explorer).toBeVisible();
  return explorer;
}

/**
 * Opens the thread's side panel if it is closed and, when a tab is named ("Diff" for Changes, "Browser", "Activity",
 * "Side chat", "Tools"), selects it. Returns the panel. The panel is closed on a narrower window until the
 * title bar's Show side panel button turns it on.
 */
export async function openPanelTab(page: Page, name?: string) {
  const toggle = page.getByRole("button", { name: "Show side panel", exact: true });
  // A freshly started dev server compiles the page on its first load.
  await expect(toggle).toBeVisible({ timeout: 30_000 });
  if ((await toggle.getAttribute("aria-pressed")) !== "true") await toggle.click();
  const panel = page.getByRole("complementary", { name: "Thread context" });
  await expect(panel).toBeVisible();
  await waitForContextSettled(page);
  if (name === undefined) return panel;
  // The panel starts with no tab: a tab that is not in the strip opens from the + launcher. The Diff tab is named Changes.
  const label = name === "Diff" ? "Changes" : name === "Linked threads" ? "Activity" : name === "Library" ? "Tools" : name;
  const tab = panel.getByRole("tab", { name: label, exact: true });
  if ((await tab.count()) === 0) {
    await panel.getByRole("button", { name: "Open a tab", exact: true }).click();
    await page.getByRole("menuitem", { name: label }).click();
  }
  await expect(tab).toBeVisible();
  if ((await tab.getAttribute("aria-selected")) !== "true") await tab.click();
  await expect(tab).toHaveAttribute("aria-selected", "true");
  if (name === "Linked threads") {
    const linked = panel.getByRole("group", { name: "Activity section" }).getByRole("button", { name, exact: true });
    await linked.click();
    await expect(linked).toHaveAttribute("aria-pressed", "true");
  } else if (name === "Library") {
    const library = panel.getByRole("region", { name, exact: true });
    if (!(await library.isVisible())) await panel.getByRole("button", { name, exact: true }).click();
    await expect(library).toBeVisible();
  }
  return panel;
}
