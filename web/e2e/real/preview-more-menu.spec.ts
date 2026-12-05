import { expect, test, type Page } from "@playwright/test";
import { createServer, type Server } from "node:http";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/** H35: the Preview's more menu against the real service and its headless Chrome: hard reload, zoom, appearance, the device toolbar, both confirm dialogs and the two confirmed clears. */
let site: Server;
let service: Service;
let threadId = "";
let origin = "";
let tabId = "";
/** What the page's own server saw: every request with the Cookie header it carried. */
const pages: { cookie: string | undefined }[] = [];
let assets = 0;

test.beforeAll(async () => {
  site = createServer((request, response) => {
    if (request.url === "/asset.js") {
      assets += 1;
      response.setHeader("Content-Type", "text/javascript");
      response.setHeader("Cache-Control", "max-age=3600");
      response.end("window.asset = 1;");
      return;
    }
    if (request.url === "/favicon.ico") {
      response.statusCode = 404;
      response.end();
      return;
    }
    pages.push({ cookie: request.headers.cookie });
    // The session cookie is only issued when the page arrives without one, so a cleared jar is seen as a request with none.
    if (!request.headers.cookie) response.setHeader("Set-Cookie", "session=abc; Path=/");
    response.setHeader("Content-Type", "text/html");
    response.setHeader("Cache-Control", "no-store");
    response.end(`<title>More menu</title><script src="/asset.js"></script><p>menu page</p>`);
  });
  await new Promise<void>((resolve) => site.listen(0, "127.0.0.1", resolve));
  const address = site.address();
  if (!address || typeof address === "string") throw new Error("Missing site address");
  origin = `http://127.0.0.1:${address.port}`;
  const started = await startProject({ fakeEngines: true });
  service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: started.projectId, engine: "codex", title: "More menu" });
  threadId = thread.id;
  const tab = await service.api<{ id: string }>("POST", `/api/threads/${threadId}/previews`, { url: `${origin}/` });
  tabId = tab.id;
});

test.afterAll(async () => {
  // Each step runs even when an earlier one failed; the first failure is the one reported.
  let failure: unknown;
  const attempt = async (step: () => Promise<unknown>) => {
    try {
      await step();
    } catch (error) {
      failure ??= error;
    }
  };
  if (service) {
    await attempt(async () => {
      if (!threadId) return;
      const base = `/api/threads/${threadId}/previews`;
      for (const tab of await service.api<{ id: string }[]>("GET", base)) {
        await service.api("DELETE", `${base}/${tab.id}`);
        await expect.poll(() => existsSync(join(service.dataDir, "preview-profiles", tab.id))).toBe(false);
      }
    });
    await attempt(() => service.stop());
  }
  if (site) await attempt(() => new Promise<void>((resolve, reject) => site.close((error) => error ? reject(error) : resolve())));
  if (failure) throw failure;
});

const tabState = async () => (await service.api<{ id: string; zoom: number; appearance: string }[]>("GET", `/api/threads/${threadId}/previews`)).find((entry) => entry.id === tabId);

// One tab and one page server are shared, so the tests run in order; each leaves the tab loaded and usable.
test.describe.configure({ mode: "serial" });

/** The requests the browser sends to this tab's clear route, so Cancel can be shown to send none. */
const watchClears = (page: Page) => {
  const sent: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${threadId}/previews/${tabId}/clear`) sent.push(request.postData() ?? "");
  });
  return sent;
};

const openPreview = async (page: Page) => {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  await openPanelTab(page, "Browser");
  const panel = page.getByRole("region", { name: "Browser panel", exact: true });
  await expect(panel.getByRole("tab", { name: "More menu", exact: true })).toBeVisible();
  const more = async () => {
    await panel.getByRole("button", { name: "More page actions" }).click();
    return page.getByRole("menu", { name: "Page actions" });
  };
  return { panel, more };
};

test("the more menu's hard reload, zoom, appearance and device toolbar act on the real tab, and both clear dialogs can be cancelled", async ({ page }) => {
  const clears = watchClears(page);
  const { more } = await openPreview(page);
  await expect.poll(() => assets).toBe(1);
  await expect.poll(() => pages.length).toBe(1);
  expect(pages[0]!.cookie).toBeUndefined();

  // Hard reload: the page and the cached script are fetched again.
  await (await more()).getByRole("menuitem", { name: "Hard reload", exact: true }).click();
  await expect.poll(() => assets).toBe(2);
  expect(pages.length).toBe(2);
  expect(pages[1]!.cookie).toBe("session=abc");

  // Zoom: in, out and Actual size each reach the service.
  await (await more()).getByRole("menuitem", { name: "Zoom in", exact: true }).click();
  await expect.poll(async () => (await tabState())?.zoom).toBe(1.25);
  await (await more()).getByRole("menuitem", { name: "Zoom in", exact: true }).click();
  await expect.poll(async () => (await tabState())?.zoom).toBe(1.5);
  await (await more()).getByRole("menuitem", { name: "Zoom out", exact: true }).click();
  await expect.poll(async () => (await tabState())?.zoom).toBe(1.25);
  await (await more()).getByRole("menuitem", { name: "Actual size", exact: true }).click();
  await expect.poll(async () => (await tabState())?.zoom).toBe(1);

  // Appearance: the three choices, the tab's own marked.
  expect((await tabState())?.appearance).toBe("system");
  for (const [name, value] of [["Dark", "dark"], ["Light", "light"], ["System", "system"]] as const) {
    await (await more()).getByRole("menuitem", { name: "Appearance", exact: true }).click();
    const submenu = page.getByRole("menu", { name: "Appearance" });
    await submenu.getByRole("menuitem", { name, exact: true }).click();
    await expect.poll(async () => (await tabState())?.appearance).toBe(value);
  }
  await (await more()).getByRole("menuitem", { name: "Appearance", exact: true }).click();
  await expect(page.getByRole("menu", { name: "Appearance" }).getByRole("menuitem", { name: "System", exact: true })).toHaveAttribute("aria-current", "true");
  await page.keyboard.press("Escape");

  // Device toolbar: shown from the menu, hidden from the menu.
  await expect(page.getByRole("toolbar", { name: "Device toolbar" })).toHaveCount(0);
  await (await more()).getByRole("menuitem", { name: "Show device toolbar", exact: true }).click();
  await expect(page.getByRole("toolbar", { name: "Device toolbar" })).toBeVisible();
  await (await more()).getByRole("menuitem", { name: "Hide device toolbar", exact: true }).click();
  await expect(page.getByRole("toolbar", { name: "Device toolbar" })).toHaveCount(0);

  // The menu has no DevTools entry; the separate window is the desktop shell's, so it is disabled in a browser.
  const menu = await more();
  await expect(menu.getByRole("menuitem", { name: /DevTools/ })).toHaveCount(0);
  await expect(menu.getByRole("menuitem", { name: "Open in separate window", exact: true })).toBeDisabled();
  await page.keyboard.press("Escape");

  // Clear cookies: the dialog names the reload; Cancel sends nothing.
  const before = pages.length;
  await (await more()).getByRole("menuitem", { name: "Clear cookies", exact: true }).click();
  const cookies = page.getByRole("dialog", { name: "Clear cookies for this preview?" });
  await expect(cookies).toContainText("The page reloads.");
  await cookies.getByRole("button", { name: "Cancel" }).click();
  await expect(cookies).toHaveCount(0);
  await expect(page.getByText("Cookies cleared")).toHaveCount(0);
  expect(clears).toEqual([]);

  // Clear cache: Cancel keeps the cache.
  const scripts = assets;
  await (await more()).getByRole("menuitem", { name: "Clear cache", exact: true }).click();
  const cache = page.getByRole("dialog", { name: "Clear cache for this preview?" });
  await expect(cache).toBeVisible();
  await cache.getByRole("button", { name: "Cancel" }).click();
  await expect(cache).toHaveCount(0);
  await expect(page.getByText("Cache cleared")).toHaveCount(0);
  expect(clears).toEqual([]);
  // Nothing was cleared, so the page is neither reloaded nor refetched. A bounded poll, not a fixed wait.
  await expect.poll(() => [pages.length, assets], { timeout: 1000 }).toEqual([before, scripts]);
  expect(tabId).not.toBe("");
});

/** #2672: the dialog and the toast say the page reloads after a confirmed clear, but the service only empties the jar or cache. These assert what the dialog promises; they are expected to fail until the service reloads the page. */
const BUG_2672 = "#2672: Clear cookies / Clear cache says the page reloads but the service does not reload it; https://github.com/orbyn-dev/orbyn-engineering/issues/2672";

test("a confirmed Clear cookies reloads the page, which then arrives with no cookie", async ({ page }) => {
  test.fail(true, BUG_2672);
  const clears = watchClears(page);
  const { panel, more } = await openPreview(page);
  const before = pages.length;
  try {
    await (await more()).getByRole("menuitem", { name: "Clear cookies", exact: true }).click();
    await page.getByRole("dialog", { name: "Clear cookies for this preview?" }).getByRole("button", { name: "Clear cookies" }).click();
    await expect(page.getByText("Cookies cleared · the page reloaded")).toBeVisible();
    expect(clears).toHaveLength(1);
    await expect.poll(() => pages.length, { timeout: 3000 }).toBeGreaterThan(before);
    expect(pages.at(-1)!.cookie).toBeUndefined();
  } finally {
    // Leave the tab loaded either way, so the next test starts from a page.
    await panel.getByRole("button", { name: "Reload", exact: true }).click();
    await expect.poll(() => pages.length).toBeGreaterThan(before);
  }
});

test("a confirmed Clear cache reloads the page, which fetches the script again", async ({ page }) => {
  test.fail(true, BUG_2672);
  const clears = watchClears(page);
  const { panel, more } = await openPreview(page);
  const scripts = assets;
  const loads = pages.length;
  try {
    await (await more()).getByRole("menuitem", { name: "Clear cache", exact: true }).click();
    await page.getByRole("dialog", { name: "Clear cache for this preview?" }).getByRole("button", { name: "Clear cache" }).click();
    await expect(page.getByText("Cache cleared · the page reloaded")).toBeVisible();
    expect(clears).toHaveLength(1);
    await expect.poll(() => assets, { timeout: 3000 }).toBeGreaterThan(scripts);
  } finally {
    await panel.getByRole("button", { name: "Reload", exact: true }).click();
    await expect.poll(() => pages.length).toBeGreaterThan(loads);
  }
});
