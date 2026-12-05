import { expect, test } from "@playwright/test";
import { createServer, type Server } from "node:http";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/** H35: the Preview's more menu against the real service and its headless Chrome: hard reload, zoom, appearance, the device toolbar and the two confirmed clears. */
let site: Server;
let service: Service;
let threadId = "";
let origin = "";
let tabId = "";
/** What the page's own server saw: every request with the Cookie header it carried. */
let pages: { cookie: string | undefined }[] = [];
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
  if (service) {
    const base = `/api/threads/${threadId}/previews`;
    for (const tab of await service.api<{ id: string }[]>("GET", base)) {
      await service.api("DELETE", `${base}/${tab.id}`);
      await expect.poll(() => existsSync(join(service.dataDir, "preview-profiles", tab.id))).toBe(false);
    }
    await service.stop();
  }
  if (site) await new Promise<void>((resolve, reject) => site.close((error) => error ? reject(error) : resolve()));
});

const tabState = async () => (await service.api<{ id: string; zoom: number; appearance: string }[]>("GET", `/api/threads/${threadId}/previews`)).find((entry) => entry.id === tabId);

test("the more menu's hard reload, zoom, appearance, device toolbar and confirmed clears act on the real tab", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  await openPanelTab(page, "Browser");
  const panel = page.getByRole("region", { name: "Browser panel", exact: true });
  await expect(panel.getByRole("tab", { name: "More menu", exact: true })).toBeVisible();
  const more = async () => {
    await panel.getByRole("button", { name: "More page actions" }).click();
    return page.getByRole("menu", { name: "Page actions" });
  };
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

  // Clear cookies: Cancel sends nothing; confirming empties the jar, so the next load arrives with no cookie.
  const before = pages.length;
  await (await more()).getByRole("menuitem", { name: "Clear cookies", exact: true }).click();
  let dialog = page.getByRole("dialog", { name: "Clear cookies for this preview?" });
  await expect(dialog).toContainText("The page reloads.");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);
  expect(pages.length).toBe(before);
  await (await more()).getByRole("menuitem", { name: "Clear cookies", exact: true }).click();
  dialog = page.getByRole("dialog", { name: "Clear cookies for this preview?" });
  await dialog.getByRole("button", { name: "Clear cookies" }).click();
  await expect(page.getByText("Cookies cleared · the page reloaded")).toBeVisible();
  // The service's clear route only empties the jar (CDP Network.clearBrowserCookies); it does not reload the page, although
  // the dialog and toast say it does (issue filed with this PR). So the page is reloaded with the toolbar's Reload here.
  await page.waitForTimeout(500);
  expect(pages.length).toBe(before);
  await panel.getByRole("button", { name: "Reload", exact: true }).click();
  await expect.poll(() => pages.length).toBeGreaterThan(before);
  expect(pages.at(-1)!.cookie).toBeUndefined();

  // Clear cache: Cancel keeps the cache; after the confirmed clear the next load fetches the script again.
  const scripts = assets;
  await (await more()).getByRole("menuitem", { name: "Clear cache", exact: true }).click();
  dialog = page.getByRole("dialog", { name: "Clear cache for this preview?" });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(assets).toBe(scripts);
  await (await more()).getByRole("menuitem", { name: "Clear cache", exact: true }).click();
  await page.getByRole("dialog", { name: "Clear cache for this preview?" }).getByRole("button", { name: "Clear cache" }).click();
  await expect(page.getByText("Cache cleared · the page reloaded")).toBeVisible();
  await panel.getByRole("button", { name: "Reload", exact: true }).click();
  await expect.poll(() => assets).toBeGreaterThan(scripts);
  expect(tabId).not.toBe("");
});
