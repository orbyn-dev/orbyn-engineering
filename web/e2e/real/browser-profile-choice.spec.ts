import { expect, test, type Page } from "@playwright/test";
import { createServer, type Server } from "node:http";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H10, the Browser panel's Profile choice on the real service: with no profile there is no Profile select; a profile made
 * through the service is offered in a fresh tab beside "None, ends with the tab"; choosing Work sends its id on the preview
 * it opens and holds the profile while that tab lives, and closing the tab releases it. The page is a local site, so it loads.
 */

type Profile = { id: string; name: string; in_use: boolean };
type Tab = { id: string; profile: string | null };

let site: Server;
let service: Service;
let threadId = "";
let origin = "";

test.beforeAll(async () => {
  site = createServer((request, response) => {
    response.setHeader("Content-Type", "text/html");
    response.end(`<title>Page ${request.url}</title><p>${request.url}</p>`);
  });
  await new Promise<void>((resolve) => site.listen(0, "127.0.0.1", resolve));
  const address = site.address();
  if (!address || typeof address === "string") throw new Error("Missing site address");
  origin = `http://127.0.0.1:${address.port}`;
  const started = await startProject({ fakeEngines: true });
  service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: started.projectId, engine: "codex", title: "Profile choice" });
  threadId = thread.id;
});

test.afterAll(async () => {
  if (service) {
    const base = `/api/threads/${threadId}/previews`;
    for (const tab of await service.api<Tab[]>("GET", base)) {
      await service.api("DELETE", `${base}/${tab.id}`);
      await expect.poll(() => existsSync(join(service.dataDir, "preview-profiles", tab.id))).toBe(false);
    }
    await service.stop();
  }
  if (site) await new Promise<void>((resolve, reject) => site.close((error) => (error ? reject(error) : resolve())));
});

const previews = () => `/api/threads/${threadId}/previews`;
const profiles = () => service.api<Profile[]>("GET", "/api/browser-profiles");
const workProfile = async (id: string) => (await profiles()).find((one) => one.id === id);
const browser = (page: Page) => page.getByRole("region", { name: "Browser panel", exact: true });
const profileSelect = (page: Page) => browser(page).getByRole("button", { name: "Profile", exact: true });
const addressBar = (page: Page) => browser(page).getByRole("combobox", { name: "Search or enter URL" });

test("a named profile is chosen for a tab, held while it is open and released when it closes", async ({ page }) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  await openPanelTab(page, "Browser");

  // 1: no profile, so no Profile choice.
  await expect(browser(page).getByRole("heading", { name: "No preview open", exact: true })).toBeVisible();
  await expect(profileSelect(page)).toHaveCount(0);

  // 2: a profile made through the service appears in a fresh tab beside none.
  const work = await service.api<Profile>("POST", "/api/browser-profiles", { name: "Work" });
  await page.reload();
  await openPanelTab(page, "Browser");
  const select = profileSelect(page);
  await expect(select).toBeVisible();
  await expect(select).toHaveText("None, ends with the tab");
  await select.click();
  await expect(page.getByRole("option")).toHaveText(["None, ends with the tab", "Work"]);

  // 3: choosing Work sends its id on the preview the address bar opens.
  await page.getByRole("option", { name: "Work", exact: true }).click();
  await addressBar(page).fill(`${origin}/one`);
  const sent = page.waitForRequest((request) => request.method() === "POST" && /\/previews$/.test(new URL(request.url()).pathname));
  await addressBar(page).press("Enter");
  expect((await sent).postDataJSON().profile).toBe(work.id);
  await expect(browser(page).getByRole("img", { name: /^Page at/ })).toBeVisible({ timeout: 40_000 });

  // 4: the tab holds the profile, and a second fresh tab offers Work disabled.
  await expect.poll(async () => (await workProfile(work.id))?.in_use).toBe(true);
  await browser(page).getByRole("button", { name: "New tab", exact: true }).click();
  const second = profileSelect(page);
  await expect(second).toBeVisible();
  await second.click();
  await expect(page.getByRole("option")).toHaveText(["None, ends with the tab", "Work"]);
  await expect(page.getByRole("option", { name: "Work", exact: true })).toBeDisabled();
  await page.keyboard.press("Escape");

  // 5: closing the tab releases the profile.
  const tab = (await service.api<Tab[]>("GET", previews())).find((one) => one.profile === work.id);
  if (!tab) throw new Error("The Work tab is missing");
  await service.api("DELETE", `${previews()}/${tab.id}`);
  await expect.poll(async () => (await workProfile(work.id))?.in_use).toBe(false);
});
