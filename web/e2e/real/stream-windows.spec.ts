import { expect, test, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * Several windows on one service. A browser allows six HTTP/1.1 connections per origin, shared by every window of one browser
 * context, and a window that holds one long-lived stream per topic (environment, shell, the open thread) fills that pool with
 * two windows: the ordinary requests of every window then queue, and the pages draw "Paused" and "Couldn't load threads"
 * (found by terminal-attention.spec.ts:82). With one multiplexed stream per window (`GET /api/stream`, `/api/stream/connections`
 * counts them) four windows hold four connections and all of them load and follow the service.
 *
 * Real orbynd and a real page; no route is mocked. Not covered: a desktop webview (a Chromium context stands in for it) and
 * more than four windows.
 */

test.setTimeout(120_000);

const WINDOWS = 4;
let service: Service;
let threadId = "";

test.beforeAll(async () => {
  const started = await startProject({ fakeEngines: true, env: { ORBYN_E2E_STREAM_CONNECTIONS: "1" } });
  service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: started.projectId, engine: "claude", title: "Many windows" });
  threadId = thread.id;
});
test.afterAll(() => service?.stop());

async function openWindow(page: Page): Promise<Page> {
  const window = await page.context().newPage();
  await window.setViewportSize({ width: 1200, height: 800 });
  await window.goto(`${service.page}#/threads/${threadId}`);
  return window;
}

/** A window that reached the service: its thread is open with the composer, and no service-down text is drawn. */
async function expectLoaded(window: Page, title: string): Promise<void> {
  await expect(window.getByRole("heading", { name: title, exact: true }).first()).toBeVisible({ timeout: 30_000 });
  await expect(window.getByRole("textbox", { name: /^Message/ })).toBeVisible({ timeout: 30_000 });
  await expect(window.getByRole("button", { name: "Thread menu", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(window.getByText("Can’t reach the Orbyn service on this Mac.")).toHaveCount(0);
  await expect(window.getByText("Couldn't load threads")).toHaveCount(0);
  await expect(window.getByText("Couldn't load this thread")).toHaveCount(0);
}

test("four windows on one service all load, hold one stream each, and all follow a change the service makes", async ({ page }) => {
  const windows: Page[] = [];
  for (let at = 0; at < WINDOWS; at += 1) windows.push(await openWindow(page));
  for (const window of windows) await expectLoaded(window, "Many windows");

  // A window opened or reloaded while the others hold their streams still gets its ordinary requests answered. With a stream per
  // topic, three windows already hold nine connections and a reload starves.
  const last = windows[WINDOWS - 1]!;
  await last.reload();
  await expectLoaded(last, "Many windows");

  // One stream per window: the service counts the open multiplexed streams.
  await expect.poll(async () => (await service.api<{ open: number }>("GET", "/api/stream/connections")).open, { timeout: 30_000 }).toBe(WINDOWS);

  // The streams carry live changes to every window: a rename made over the service reaches all four.
  await service.api("PATCH", `/api/threads/${threadId}`, { title: "Renamed for all windows" });
  for (const window of windows) await expectLoaded(window, "Renamed for all windows");

  // Closing a window closes its stream.
  await windows[0]!.close();
  await expect.poll(async () => (await service.api<{ open: number }>("GET", "/api/stream/connections")).open, { timeout: 30_000 }).toBe(WINDOWS - 1);
  for (const window of windows.slice(1)) await expectLoaded(window, "Renamed for all windows");
});
