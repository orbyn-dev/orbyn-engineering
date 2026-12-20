import { selectNative } from "../support/nativeSelect";
import { expect, test, type Page } from "@playwright/test";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H2: the Browser panel's address bar and its search engines in a real browser against the real service: each of the six
 * engines (and a custom address) turns typed words into its own search address, a bad custom address falls back to Google,
 * a typed address stays an address, and the choice is kept across a reload. The words are typed into the real bar; what is read
 * is the address the bar then shows. Not reached: the packaged app's own window, and a search page loading (the service is offline).
 */

let service: Service;
let projectId = "";
test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true })); });
test.afterAll(() => service.stop());

const WORDS = "orbyn search test";

const bar = (page: Page) => page.getByRole("combobox", { name: "Search or enter URL" });

test("each search engine and a custom address turn typed words into its search address", async ({ page }) => {
  test.setTimeout(150_000);
  await page.setViewportSize({ width: 1400, height: 900 });
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Search engines" });
  const search = async (words: string) => {
    await page.goto(`${service.page}#/threads/${thread.id}`);
    await openPanelTab(page, "Browser");
    await expect(bar(page)).toBeVisible();
    await bar(page).fill(words);
    // The address the bar sends the service to open: what the engine turned the typed words into. The offline service may
    // refuse to load an outside page, so the request the page makes is what is read, not the page that loads.
    // A restored tab navigates in place instead of opening another tab.
    const sent = page.waitForRequest((request) =>
      request.method() === "POST" && /\/previews(?:\/[^/]+\/navigate)?$/.test(new URL(request.url()).pathname),
    );
    await bar(page).press("Enter");
    const shown = (await sent).postDataJSON().url as string;
    return shown;
  };
  const revealSearchSettings = async () => {
    const more = page.getByRole("button", { name: "More chat & links", exact: true });
    if (await more.getAttribute("aria-expanded") === "false") await more.click();
    await expect(more).toHaveAttribute("aria-expanded", "true");
  };
  const choose = async (value: string, custom?: string) => {
    await page.goto(`${service.page}#/settings/chat`);
    await revealSearchSettings();
    await selectNative(page, "Search engine", value);
    if (custom !== undefined) await page.getByLabel("Search address", { exact: true }).fill(custom);
  };

  const expected: [string, RegExp][] = [
    ["DuckDuckGo", /^https:\/\/duckduckgo\.com\/\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["Google", /^https:\/\/www\.google\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["Bing", /^https:\/\/www\.bing\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["Brave", /^https:\/\/search\.brave\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["Kagi", /^https:\/\/kagi\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["Startpage", /^https:\/\/www\.startpage\.com\/(do\/search|sp\/search)\?.*orbyn(\+|%20)search(\+|%20)test/],
  ];
  for (const [value, pattern] of expected) {
    await choose(value);
    expect(await search(WORDS), value).toMatch(pattern);
  }

  // A typed address stays an address whatever the engine is.
  await choose("Google");
  expect(await search("example.com/docs")).toMatch(/^https?:\/\/example\.com\/docs/);

  // With no saved custom address, a missing placeholder leaves searches on Google.
  await choose("Custom…", "https://nowhere.example.test/");
  await expect(page.getByRole("alert").filter({ hasText: /%s/ })).toBeVisible();
  expect(await search(WORDS)).toMatch(/^https:\/\/www\.google\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/);

  // A custom address with one %s is used, and the settings page previews it.
  await choose("Custom…", "https://search.example.test/find?term=%s");
  await expect(page.locator(".search-address-preview")).toContainText("https://search.example.test/find?term=");
  expect(await search(WORDS)).toMatch(/^https:\/\/search\.example\.test\/find\?term=orbyn(\+|%20)search(\+|%20)test/);

  // The choice is kept across a reload of the page.
  await page.goto(`${service.page}#/settings/chat`);
  await page.reload();
  await revealSearchSettings();
  await expect(page.getByLabel("Search engine", { exact: true })).toHaveText("Custom…");
  await expect(page.getByLabel("Search address", { exact: true })).toHaveValue("https://search.example.test/find?term=%s");

  // An invalid edit must leave the last valid address in use.
  await page.getByLabel("Search address", { exact: true }).fill("https://nowhere.example.test/");
  await expect(page.getByRole("alert").filter({ hasText: /%s/ })).toBeVisible();
  expect(await search(WORDS)).toMatch(/^https:\/\/search\.example\.test\/find\?term=orbyn(\+|%20)search(\+|%20)test/);
});
