import { expect, test, type Locator, type Page } from "@playwright/test";
import { createServer, type Server } from "node:http";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * The Preview's more menu opens over a live frame that keeps changing. Does an item still receive a real click while
 * frames stream? The desktop debug app once showed "Open in separate window" not firing under a coordinate click; this
 * decides in a real browser whether the menu is layered under or behind the frame, or whether that was the input tool.
 *
 * Every click here is Playwright's own with its actionability checks (visible, stable, enabled, receives pointer events at
 * the click point); none is forced. A spec never pins a bug as expected: if the click is swallowed, mark the failing test
 * with test.fail and the issue link rather than asserting the swallow.
 */
let site: Server;
let origin = "";

const ITEMS = ["Hard reload", "Zoom in", "Zoom out", "Actual size", "Appearance", "Show device toolbar", "Float over chat", "Move to another panel", "Open in separate window", "Clear cookies", "Clear cache"];

test.beforeAll(async () => {
  // The page repaints every 50 ms, so the service has a new frame to send for as long as the test runs.
  site = createServer((request, response) => {
    if (request.url === "/favicon.ico") {
      response.statusCode = 404;
      response.end();
      return;
    }
    response.setHeader("Content-Type", "text/html");
    response.setHeader("Cache-Control", "no-store");
    response.end(`<title>Streaming page</title><body style="margin:0"><div id="tick" style="height:100vh;font:48px monospace"></div><script>
let n = 0;
setInterval(() => { n += 1; const tick = document.getElementById("tick"); tick.textContent = "tick " + n; tick.style.background = "hsl(" + ((n * 7) % 360) + " 70% 60%)"; }, 50);
</script></body>`);
  });
  await new Promise<void>((resolve) => site.listen(0, "127.0.0.1", resolve));
  const address = site.address();
  if (!address || typeof address === "string") throw new Error("Missing site address");
  origin = `http://127.0.0.1:${address.port}`;
});

test.afterAll(async () => {
  if (site) await new Promise<void>((resolve, reject) => site.close((error) => error ? reject(error) : resolve()));
});

interface Opened {
  service: Service;
  threadId: string;
  tabId: string;
}

const tabState = async ({ service, threadId, tabId }: Opened) =>
  (await service.api<{ id: string; zoom: number }[]>("GET", `/api/threads/${threadId}/previews`)).find((entry) => entry.id === tabId);

/** A real service with one preview tab on the streaming page. `shell` starts it as the desktop app's child. */
async function open(shell: boolean): Promise<Opened> {
  const started = await startProject({ fakeEngines: true, parentStdin: shell });
  const service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: started.projectId, engine: "codex", title: "Menu over frame" });
  const tab = await service.api<{ id: string }>("POST", `/api/threads/${thread.id}/previews`, { url: `${origin}/` });
  return { service, threadId: thread.id, tabId: tab.id };
}

async function close({ service, threadId }: Opened) {
  let failure: unknown;
  try {
    const base = `/api/threads/${threadId}/previews`;
    for (const tab of await service.api<{ id: string }[]>("GET", base)) {
      await service.api("DELETE", `${base}/${tab.id}`);
      await expect.poll(() => existsSync(join(service.dataDir, "preview-profiles", tab.id))).toBe(false);
    }
  } catch (error) {
    failure = error;
  }
  await service.stop();
  if (failure) throw failure;
}

/** Counts the frames the page's own preview socket receives, so "still streaming" is read from the wire. */
function countFrames(page: Page) {
  const seen = { frames: 0 };
  page.on("websocket", (socket) => {
    if (new URL(socket.url()).pathname.startsWith("/ws/preview/")) socket.on("framereceived", () => { seen.frames += 1; });
  });
  return seen;
}

async function showPage(page: Page, { service, threadId }: Opened) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const seen = countFrames(page);
  await page.goto(`${service.page}#/threads/${threadId}`);
  await openPanelTab(page, "Browser");
  const panel = page.getByRole("region", { name: "Browser panel", exact: true });
  await expect(panel.getByRole("tab", { name: "Streaming page", exact: true })).toBeVisible();
  const frame = panel.getByRole("img", { name: /Page at/ });
  await expect(frame).toBeVisible();
  // Streaming for real: frames keep arriving on the socket and the picture itself keeps changing.
  await expect.poll(() => seen.frames, { timeout: 15_000 }).toBeGreaterThan(3);
  const first = await frame.getAttribute("src");
  await expect.poll(async () => (await frame.getAttribute("src")) !== first, { timeout: 15_000 }).toBe(true);
  return { panel, frame, seen };
}

const openMenu = async (page: Page, panel: Locator) => {
  await panel.getByRole("button", { name: "More page actions" }).click();
  const menu = page.getByRole("menu", { name: "Page actions" });
  await expect(menu).toBeVisible();
  return menu;
};

/** Frames that arrive after this call returns, so a check can show the stream was running while it happened. */
const framesAfter = async (seen: { frames: number }, count = 2) => {
  const before = seen.frames;
  await expect.poll(() => seen.frames, { timeout: 15_000 }).toBeGreaterThanOrEqual(before + count);
};

/** What is topmost at the item's centre: inside this menu and this item, and not the page's frame image. */
async function hitAtCentre(item: Locator) {
  return item.evaluate((element) => {
    const box = element.getBoundingClientRect();
    const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    return {
      inItem: hit !== null && element.contains(hit),
      inMenu: hit?.closest('[role="menu"]') !== null && hit !== null,
      isFrame: hit instanceof HTMLImageElement && hit.classList.contains("browser-frame"),
      hit: hit ? `${hit.tagName.toLowerCase()}${hit.className ? `.${String(hit.className).split(" ").join(".")}` : ""}` : "none",
    };
  });
}

test("every item of the more menu is topmost at its centre while the live frame streams, and a real click on Zoom in reaches the service", async ({ page }) => {
  const opened = await open(true);
  try {
    const { panel, frame, seen } = await showPage(page, opened);
    const menu = await openMenu(page, panel);

    // Whether the menu even lies over the frame is a fact of the layout, recorded rather than assumed.
    const menuBox = await menu.boundingBox();
    const frameBox = await frame.boundingBox();
    if (!menuBox || !frameBox) throw new Error("Missing menu or frame box");
    const overlaps = menuBox.x < frameBox.x + frameBox.width && menuBox.x + menuBox.width > frameBox.x && menuBox.y < frameBox.y + frameBox.height && menuBox.y + menuBox.height > frameBox.y;
    test.info().annotations.push({ type: "menu overlaps the frame", description: String(overlaps) });

    for (const name of ITEMS) {
      const item = menu.getByRole("menuitem", { name, exact: true });
      await expect(item, name).toBeVisible();
      const hit = await hitAtCentre(item);
      expect(hit.isFrame, `${name}: the frame image is under the item's centre (${hit.hit})`).toBe(false);
      expect(hit.inMenu, `${name}: the item's centre is not inside the menu (${hit.hit})`).toBe(true);
      expect(hit.inItem, `${name}: the item's centre belongs to another element (${hit.hit})`).toBe(true);
    }
    // The stream was still running across those checks.
    await framesAfter(seen);

    // A real click, with Playwright's actionability and without force, while frames keep arriving.
    expect((await tabState(opened))?.zoom).toBe(1);
    const sent = seen.frames;
    await menu.getByRole("menuitem", { name: "Zoom in", exact: true }).click({ timeout: 10_000 });
    await expect.poll(async () => (await tabState(opened))?.zoom).toBe(1.25);
    await expect(menu).toHaveCount(0);
    await expect.poll(() => seen.frames, { timeout: 15_000 }).toBeGreaterThan(sent + 1);
  } finally {
    await close(opened);
  }
});

test("Open in separate window takes a real click over the streaming frame and the service accepts it", async ({ page }) => {
  // Started as the desktop app's child, so the service reports a shell and the item is enabled; the window itself is the shell's.
  const opened = await open(true);
  try {
    const { panel, seen } = await showPage(page, opened);
    const menu = await openMenu(page, panel);
    const item = menu.getByRole("menuitem", { name: "Open in separate window", exact: true });
    await expect(item).toBeEnabled();
    const hit = await hitAtCentre(item);
    expect(hit.isFrame, `the frame image is under the item's centre (${hit.hit})`).toBe(false);
    expect(hit.inItem, `the item's centre belongs to another element (${hit.hit})`).toBe(true);

    const route = `/api/threads/${opened.threadId}/previews/${opened.tabId}/window`;
    const sent = seen.frames;
    const reply = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === route, { timeout: 10_000 });
    await item.click({ timeout: 10_000 });
    expect((await reply).status()).toBe(204);
    await expect(menu).toHaveCount(0);
    await expect.poll(() => seen.frames, { timeout: 15_000 }).toBeGreaterThan(sent + 1);
  } finally {
    await close(opened);
  }
});

test("in a plain browser, with no desktop shell, Open in separate window is disabled yet on top of the frame, and sends nothing", async ({ page }) => {
  const opened = await open(false);
  try {
    const { panel, seen } = await showPage(page, opened);
    const windows: string[] = [];
    page.on("request", (request) => {
      if (request.method() === "POST" && new URL(request.url()).pathname.endsWith("/window")) windows.push(request.url());
    });
    const menu = await openMenu(page, panel);
    const item = menu.getByRole("menuitem", { name: "Open in separate window", exact: true });
    await expect(item).toBeDisabled();
    const hit = await hitAtCentre(item);
    expect(hit.isFrame, `the frame image is under the item's centre (${hit.hit})`).toBe(false);
    expect(hit.inMenu, `the item's centre is not inside the menu (${hit.hit})`).toBe(true);
    // A disabled item sends nothing, however long the stream runs beside it.
    await framesAfter(seen);
    expect(windows).toEqual([]);
    // The other items still work beside it: the menu is open and takes a real click.
    await menu.getByRole("menuitem", { name: "Zoom in", exact: true }).click({ timeout: 10_000 });
    await expect.poll(async () => (await tabState(opened))?.zoom).toBe(1.25);
  } finally {
    await close(opened);
  }
});
