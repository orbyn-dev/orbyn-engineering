import { expect, type Locator, type Page, type Response } from "@playwright/test";

export const WORKSPACE_LOAD_TIMEOUT = 25_000;
export const APP_PROJECT_NAME = "orbyn-engineering-app";
export const APP_PROJECT_PATH = "/Users/dev/code/orbyn-engineering-app";
export const THREAD_DONE_TITLE = "Explain how the event log resumes";
export const THREAD_DONE_FILE =
  "crates/orbyn-core/src/runs/owner/fencing/compare_and_set_previous_state_transition.rs";

export type ThemeVariant = "light" | "dark" | "dim";

export const codeRegion = (page: Page): Locator =>
  page.getByRole("region", { name: "Code workspace" });

export const codeTopBar = (page: Page): Locator =>
  page.locator('header.titlebar[data-code="true"]');

export const modeSwitch = (page: Page): Locator =>
  page.getByRole("group", { name: "Workspace mode" });

export const explorerPane = (page: Page): Locator =>
  codeRegion(page).getByRole("complementary", { name: "Explorer", exact: true });

export const explorerRow = (page: Page, path: string): Locator =>
  explorerPane(page).locator(`.code-row[title="${path}"]`);

export const editorBox = (page: Page, path: string): Locator =>
  codeRegion(page).getByRole("textbox", { name: path, exact: true });

export const dockedThreadPane = (page: Page): Locator => page.locator(".ide-thread-pane");

export interface PageHealthMonitor {
  ideStatuses: Array<{ method: string; path: string; status: number }>;
  notFoundRoutes: string[];
  forbiddenRoutes: string[];
  pageErrors: string[];
  consoleErrors: string[];
  assertNoIdeNotFound(): void;
  assertNoPageErrors(): void;
}

/** Tracks `/api/ide/*`, checkout worktree routes, 404/403 responses, and uncaught page errors. */
export function attachPageHealth(page: Page): PageHealthMonitor {
  const ideStatuses: Array<{ method: string; path: string; status: number }> = [];
  const notFoundRoutes: string[] = [];
  const forbiddenRoutes: string[] = [];
  const pageErrors: string[] = [];
  const consoleErrors: string[] = [];

  page.on("response", (response: Response) => {
    const url = new URL(response.url());
    const pathname = url.pathname;
    const isIdeOrCheckout =
      pathname.startsWith("/api/ide/") ||
      /^\/api\/projects\/[^/]+\/worktrees(?:\/|$)/.test(pathname) ||
      /^\/api\/threads\/[^/]+\/(?:files|paths\/resolve)(?:\/|$)/.test(pathname);
    if (isIdeOrCheckout) {
      ideStatuses.push({
        method: response.request().method(),
        path: pathname,
        status: response.status(),
      });
    }
    if (response.status() === 404 && isIdeOrCheckout) {
      notFoundRoutes.push(`${response.request().method()} ${pathname}${url.search}`);
    }
    if (response.status() === 403 && pathname.startsWith("/api/")) {
      forbiddenRoutes.push(`${response.request().method()} ${pathname}${url.search}`);
    }
  });

  page.on("pageerror", (error) => {
    pageErrors.push(error.message);
  });

  page.on("console", (message) => {
    if (message.type() === "error") {
      consoleErrors.push(message.text());
    }
  });

  return {
    ideStatuses,
    notFoundRoutes,
    forbiddenRoutes,
    pageErrors,
    consoleErrors,
    assertNoIdeNotFound() {
      expect(notFoundRoutes, "Unexpected 404 API responses").toEqual([]);
    },
    assertNoPageErrors() {
      expect(pageErrors, "Unexpected uncaught page errors").toEqual([]);
    },
  };
}

/** Resets mock state deterministically and opens the target URL (defaults to `/?mock=1`). */
export async function bootMockApp(
  page: Page,
  options: {
    to?: string;
    viewport?: { width: number; height: number };
    theme?: ThemeVariant;
  } = {},
): Promise<void> {
  const viewport = options.viewport ?? { width: 1440, height: 900 };
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize(viewport);
  if (options.theme) {
    const stored =
      options.theme === "light"
        ? { theme: "light" }
        : options.theme === "dim"
          ? { theme: "dark", darkPreset: "dim" }
          : { theme: "dark", darkPreset: null };
    await page.addInitScript(
      (prefs) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify(prefs)),
      stored,
    );
  }
  const to = options.to ?? "/?mock=1";
  await page.goto(`/__mock/scenario/default?to=${encodeURIComponent(to)}`);
  await expect(modeSwitch(page)).toBeVisible({ timeout: WORKSPACE_LOAD_TIMEOUT });
}

/** Switches theme live on the mounted document to exercise CSS tokens + CM6/xterm observers. */
export async function switchThemeLive(page: Page, variant: ThemeVariant): Promise<void> {
  await page.evaluate((next) => {
    const root = document.documentElement;
    if (next === "light") {
      delete root.dataset.theme;
      delete root.dataset.preset;
    } else if (next === "dark") {
      root.dataset.theme = "dark";
      delete root.dataset.preset;
    } else {
      root.dataset.theme = "dark";
      root.dataset.preset = "dim";
    }
    const raw = localStorage.getItem("orbyn.prefs.v1");
    const parsed = raw ? (JSON.parse(raw) as Record<string, unknown>) : {};
    parsed.theme = next === "light" ? "light" : "dark";
    parsed.darkPreset = next === "dim" ? "dim" : null;
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify(parsed));
  }, variant);
}

/** Enters Code workspace for `orbyn-engineering-app`, selecting it from Launchpad if needed. */
export async function enterAppCodeWorkspace(page: Page): Promise<void> {
  const code = codeRegion(page);
  if (!(await code.isVisible())) {
    await modeSwitch(page).getByRole("button", { name: "Code", exact: true }).click();
  }
  // The first switch loads the Code workspace bundle after the shell is already visible.
  await expect(code).toBeVisible({ timeout: WORKSPACE_LOAD_TIMEOUT });
  const projectPill = codeTopBar(page)
    .locator(".code-checkout-pill")
    .filter({ hasText: APP_PROJECT_NAME });
  const launchpadCard = code.locator(".code-launchpad-card", { hasText: APP_PROJECT_NAME });
  await expect(projectPill.or(launchpadCard).first()).toBeVisible({ timeout: 20_000 });
  if (await launchpadCard.isVisible()) {
    await launchpadCard.click();
  }
  await expect(projectPill).toBeVisible();
  await expect(code.getByRole("button", { name: "Explorer", exact: true })).toBeVisible();
}

/** Opens Explorer pane inside Code workspace if currently collapsed. */
export async function ensureExplorerOpen(page: Page): Promise<Locator> {
  const code = codeRegion(page);
  const toggle = code.getByRole("button", { name: "Explorer", exact: true });
  await expect(toggle).toBeVisible();
  if ((await toggle.getAttribute("aria-pressed")) !== "true") {
    await toggle.click();
  }
  const pane = explorerPane(page);
  await expect(pane).toBeVisible();
  return pane;
}

/**
 * Emulates a production plain-browser session (no Tauri desktop bridge and `__ORBYN_PREVIEWS__`
 * disabled inside `personKey.ts`) so `canSendPersonKey()` returns `false` across the entire app.
 */
export async function emulatePlainBrowserAuth(page: Page): Promise<void> {
  await page.route("**/src/api/personKey.ts*", async (route) => {
    const response = await route.fetch();
    const source = await response.text();
    const patched = source
      .replace(
        /typeof bridge\(\)\?\.invoke === "function"\s*\|\|\s*(?:true|__ORBYN_PREVIEWS__)/g,
        'typeof bridge()?.invoke === "function"',
      )
      .replace(
        /return (?:true|__ORBYN_PREVIEWS__) \? MOCK_KEY : null/g,
        "return null",
      );
    expect(patched, "personKey.ts plain-browser patch should apply cleanly").not.toBe(source);
    await route.fulfill({ response, body: patched });
  });
}

/** Parses `rgb(...)`, `rgba(...)`, and `color(srgb ...)` CSS colors into `[r, g, b, a]` (0..255). */
export function parseRgb(value: string): [number, number, number, number] {
  const fn = /^(rgba?|color)\(([^)]+)\)$/i.exec(value.trim());
  if (!fn) throw new Error(`Unsupported color: ${value}`);
  const [main, alphaPart] = fn[2]!.split("/");
  const numbers = main!
    .trim()
    .replace(/^srgb\s+/i, "")
    .split(/[\s,]+/)
    .filter(Boolean)
    .map(Number);
  const scale = fn[1]!.toLowerCase() === "color" ? 255 : 1;
  const alpha = alphaPart !== undefined ? Number(alphaPart.trim()) : (numbers[3] ?? 1);
  return [(numbers[0] ?? 0) * scale, (numbers[1] ?? 0) * scale, (numbers[2] ?? 0) * scale, alpha];
}
