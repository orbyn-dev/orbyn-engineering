import { expect, test, type Page } from "@playwright/test";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * The Library against a real `orbynd` started with no usable keychain (#1064). The Planned state of an
 * environment set, and the `503 keychain_unavailable` behind it, had only ever been drawn in jsdom and
 * answered at route level: the harness had no way to make the service's keychain fail, so no browser had
 * seen them against a live service. `ORBYN_E2E_KEYCHAIN_UNAVAILABLE=1` makes every keychain store answer
 * as one that is not there. This run reads what a person sees on such a service: the set is Planned in
 * the list and on its own page, the page says in its own words that values are not stored yet, every key
 * reads no value, no control offers to set one, and a value write is refused with the service's 503.
 */

/** The set page's own words for a Planned set (web/src/features/library/model.ts, `keychainNote`). */
const PLANNED_NOTE = "Values are not stored on this computer yet. The names are kept, and a workflow that lists this set runs without them.";
/** What a key with no value on this computer reads (web/src/features/library/Pages.tsx, `EnvSetPage`). */
const NO_VALUE = "No value on this computer";
const SEEDED = { name: "work-laptop", description: "Laptop variables", keys: ["API_BASE", "API_TOKEN"] };

let service: Service;
let threadId = "";
let setId = "";

/** The thread page, its side panel and the Library tab: the panel offers the tab once the summary answered. */
async function openLibrary(page: Page) {
  const probed = page.waitForResponse((response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/library");
  await page.goto(`${service.page}#/threads/${threadId}`);
  const panel = await openPanelTab(page);
  await probed;
  const tab = panel.getByRole("tab", { name: "Library", exact: true });
  if ((await tab.count()) === 0) {
    await panel.getByRole("button", { name: "Open a tab", exact: true }).click();
    await page.getByRole("menuitem", { name: "Library" }).click();
  }
  await expect(tab).toBeVisible();
  if ((await tab.getAttribute("aria-selected")) !== "true") await tab.click();
  await expect(tab).toHaveAttribute("aria-selected", "true");
  const library = panel.getByRole("region", { name: "Library" });
  await expect(library).toBeVisible({ timeout: 15_000 });
  await expect(library.getByRole("tablist", { name: "Library" })).toBeVisible();
  return library;
}

test.beforeAll(async () => {
  // The switch: this service's keychain answers every call as a machine without one does.
  const started = await startProject({ fakeEngines: true, keychainUnavailable: true });
  service = started.service;
  // Seeded through the service's own routes, the same ones the panel reads. Names need no keychain.
  const set = await service.api<{ id: string }>("POST", "/api/library/env-sets", SEEDED);
  setId = set.id;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: started.projectId, engine: "codex", title: "Library with no keychain" });
  threadId = thread.id;
});

test.afterAll(async () => {
  await service?.stop();
});

test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 900 }));

test("the set is Planned in the list and on its page, and nothing claims a value is set", async ({ page }) => {
  test.setTimeout(90_000);
  const library = await openLibrary(page);

  // The row says Planned, and the service really reads it that way.
  await library.getByRole("tab", { name: /^Personal/ }).click();
  const row = library.getByRole("button", { name: /^work-laptop/ });
  await expect(row).toContainText("2 variables · Names only");
  const read = await service.api<{ status: string; keychain: string; keys: { name: string; present: boolean }[] }>("GET", `/api/library/env-sets/${setId}`);
  expect(read).toMatchObject({
    status: "planned",
    keychain: "unavailable",
    keys: [{ name: "API_BASE", present: false }, { name: "API_TOKEN", present: false }],
  });

  // The set's own page: the Planned pill, the page's own words, and every key saying it holds no value.
  await row.click();
  await expect(library.getByRole("heading", { name: /work-laptop/ })).toContainText("Names only");
  await expect(library.getByRole("note")).toHaveText(PLANNED_NOTE);
  const variables = library.getByRole("list", { name: "Variables" });
  await expect(variables.getByRole("listitem")).toHaveCount(2);
  await expect(variables.locator("li").filter({ hasText: "API_BASE" })).toContainText(NO_VALUE);
  await expect(variables.locator("li").filter({ hasText: "API_TOKEN" })).toContainText(NO_VALUE);
  await expect(library.getByText(NO_VALUE)).toHaveCount(2);

  // Nothing offers to set a value, and nothing reads as a saved one: a Planned set is names only.
  await expect(library.getByRole("button", { name: "Add value", exact: true })).toHaveCount(0);
  await expect(library.getByRole("button", { name: "Replace value", exact: true })).toHaveCount(0);
  await expect(library.locator('[aria-label="A value is set"]')).toHaveCount(0);
});

test("a value write is refused with the service's 503 keychain_unavailable and keeps nothing", async () => {
  // The refusal the Planned state stands for, answered by this live service rather than by a mock.
  await expect(service.api("PUT", `/api/library/env-sets/${setId}/keys/API_TOKEN`, { value: "stand-in-value" })).rejects.toThrow(/503[\s\S]*keychain_unavailable/);
  // The set is unchanged: no value is claimed, and the set still reads Planned.
  const read = await service.api<{ status: string; keychain: string; keys: { name: string; present: boolean }[] }>("GET", `/api/library/env-sets/${setId}`);
  expect(read).toMatchObject({
    status: "planned",
    keychain: "unavailable",
    keys: [{ name: "API_BASE", present: false }, { name: "API_TOKEN", present: false }],
  });
});
