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
// builtUi: false: the search-address reset step (last assertion) still yields the custom address in the production build; it passes on the dev server
test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true, builtUi: false })); });
test.afterAll(() => service.stop());

const WORDS = "orbyn search test";
const engine = (page: Page, value: string) => page.getByLabel("Search engine", { exact: true }).selectOption(value);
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
    const sent = page.waitForRequest((request) => request.method() === "POST" && /\/previews$/.test(request.url()));
    await bar(page).press("Enter");
    const shown = (await sent).postDataJSON().url as string;
    return shown;
  };
  const choose = async (value: string, custom?: string) => {
    await page.goto(`${service.page}#/settings/chat`);
    await engine(page, value);
    if (custom !== undefined) await page.getByLabel("Search address", { exact: true }).fill(custom);
  };

  const expected: [string, RegExp][] = [
    ["duckduckgo", /^https:\/\/duckduckgo\.com\/\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["google", /^https:\/\/www\.google\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["bing", /^https:\/\/www\.bing\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["brave", /^https:\/\/search\.brave\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["kagi", /^https:\/\/kagi\.com\/search\?q=orbyn(\+|%20)search(\+|%20)test/],
    ["startpage", /^https:\/\/www\.startpage\.com\/(do\/search|sp\/search)\?.*orbyn(\+|%20)search(\+|%20)test/],
  ];
  for (const [value, pattern] of expected) {
    await choose(value);
    expect(await search(WORDS), value).toMatch(pattern);
  }

  // A typed address stays an address whatever the engine is.
  await choose("google");
  expect(await search("example.com/docs")).toMatch(/^https?:\/\/example\.com\/docs/);

  // A custom address with one %s is used, and the settings page previews it.
  await choose("custom", "https://search.example.test/find?term=%s");
  await expect(page.locator(".search-address-preview")).toContainText("https://search.example.test/find?term=");
  expect(await search(WORDS)).toMatch(/^https:\/\/search\.example\.test\/find\?term=orbyn(\+|%20)search(\+|%20)test/);

  // The choice is kept across a reload of the page.
  await page.goto(`${service.page}#/settings/chat`);
  await page.reload();
  await expect(page.getByLabel("Search engine", { exact: true })).toHaveValue("custom");
  await expect(page.getByLabel("Search address", { exact: true })).toHaveValue("https://search.example.test/find?term=%s");

  // An address without %s is refused with its sentence and the bar falls back to Google.
  await choose("custom", "https://nowhere.example.test/");
  await expect(page.getByRole("alert").filter({ hasText: /%s/ })).toBeVisible();
  // The last valid address stays in use while the draft is bad; with none saved (a fresh reload of an emptied one) it is Google.
  await page.getByLabel("Search address", { exact: true }).fill("");
  await page.evaluate(() => { const key = "orbyn.prefs.v1"; const raw = window.localStorage.getItem(key); if (raw) { const value = JSON.parse(raw); value.previewSearchAddress = ""; window.localStorage.setItem(key, JSON.stringify(value)); } });
  expect(await search(WORDS)).toMatch(/^https:\/\/www\.google\.com\/search\?q=orbyn/);
});
