import { expect, test, type Page } from "@playwright/test";
import type { AutopilotModes } from "../../src/generated/AutopilotModes";
import type { CapacityState } from "../../src/generated/CapacityState";
import type { CrewGlobalSettings } from "../../src/generated/CrewGlobalSettings";
import type { FlowCrewList } from "../../src/generated/FlowCrewList";
import type { ReviewCoverage } from "../../src/generated/ReviewCoverage";
import { startProject, type Service } from "./service";

/**
 * Crew Preview against the real service, which the mock specs beside it cannot reach. The flag is the service's own
 * startup choice (`ORBYN_CREW_PREVIEW=1`): with it off every Crew route answers 404 and nothing of Crew is drawn, so a
 * run whose service reports it off fails loudly in `beforeAll` rather than skipping.
 *
 * Covered here: Crew Home exposes Team, Activity and Inbox through the workspace sidebar without the retired 9-tab views; Activity
 * renders its real, empty state and Reviewer ledger from the real crew list read; legacy 9-tab hashes redirect cleanly
 * into `#/crew/team`, `#/crew/activity`, `#/crew/activity?filter=reviewer`, `#/crew/activity?filter=watches`, and `#/crew/inbox`; the Needs you inbox
 * renders from its real sources; the Review capacity and coverage screens read their real routes from the Preview hash;
 * and the bot animation preference is saved through Settings and read back from the service.
 *
 * What is not driven through the UI, honestly:
 * - The Review capacity editor is not driven here. `LiveSettings` opens its Set a limit and Change the limit editor, whose
 *   Save writes `POST /api/crew/capacity/settings`, so this spec reads the live capacity and coverage screens but saves no
 *   capacity settings. Autopilot mode persistence is checked directly through the API.
 * - Activity and Needs you have no rows on a fresh service. A task needs a real crew run and an engine (this suite never
 *   starts a live engine), and a held command needs one too, so both surfaces are asserted as the real empty state of real
 *   reads.
 * - Approving a held command needs the desktop shell's presence grant, so no approval is attempted.
 */

/** The desktop window less its native title bar, as the other real specs use it. */
const WINDOW = { width: 1280, height: 792 };
/** A fresh dev server compiles the page on its first load. */
const PAGE_READY = 30_000;
const READ_TIMEOUT = 30_000;

let service: Service;
let projectId: string;
/** Whether this service start reports the Crew Preview flag, read from the service itself. */
let preview = false;

test.beforeAll(async () => {
  // builtUi: false: Review capacity and coverage open the #/preview/crew design previews, which only the dev server serves
  ({ service, projectId } = await startProject({ crewPreview: true, builtUi: false }));
  const info = await service.api<{ crew_preview?: boolean }>("GET", "/api/info");
  preview = info.crew_preview === true;
  // A lost crewPreview flag must fail the run, not skip every Crew surface.
  expect(preview).toBe(true);
});

test.afterAll(async () => {
  await service?.stop();
});

/** The one real read for a pathname, started before the navigation that causes it. */
function read(page: Page, pathname: string) {
  return page.waitForResponse(
    (response) => response.request().method() === "GET" && new URL(response.url()).pathname === pathname,
    { timeout: READ_TIMEOUT },
  );
}

/** The answer once it arrives; a status other than 200 is the failure. */
async function answered<T extends { status(): number }>(pending: Promise<T>, pathname: string): Promise<T> {
  const response = await pending;
  expect(response.status(), `${pathname} answered ${response.status()}`).toBe(200);
  return response;
}

const workspace = (page: Page) => page.getByRole("navigation", { name: "Workspace", exact: true });

test("Crew Home opens on Team with Activity and Inbox in the workspace sidebar", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const list = read(page, "/api/crew/flow/crews");
  await page.goto(`${service.page}#/crew/team`);
  const listResponse = await answered(list, "/api/crew/flow/crews");
  expect(((await listResponse.json()) as { crews: unknown[] }).crews).toEqual([]);
  await expect(page.getByRole("heading", { name: "Project Crew", level: 1 })).toBeVisible({ timeout: PAGE_READY });
  const nav = workspace(page);
  const crew = nav.getByRole("link", { name: "Crew", exact: true });
  await expect(crew).toHaveAttribute("aria-current", "page");
  await expect(crew).toHaveAttribute("href", /^#\/crew\/team(?:\?|$)/);
  await expect(nav.getByRole("link", { name: "Activity", exact: true })).toBeVisible();
  await expect(nav.getByRole("link", { name: /^Inbox/ })).toBeVisible();
  await expect(nav.getByRole("link", { name: /^(Flow|Board|Map|Approvals)$/ })).toHaveCount(0);
  await expect(page.getByRole("tablist", { name: "Crew", exact: true })).toBeHidden();
  await expect(page.getByRole("list", { name: "Crew team" })).toBeVisible();
});

test("Activity renders the real, empty crew list and Reviewer ledger", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const list = read(page, "/api/crew/flow/crews");
  await page.goto(`${service.page}#/crew/activity`);
  const listResponse = await answered(list, "/api/crew/flow/crews");
  const body = (await listResponse.json()) as FlowCrewList;
  expect(body.crews).toEqual([]);
  expect(body.total).toBe(0);
  expect(body.next_offset ?? null).toBeNull();
  await expect(page.getByRole("heading", { name: "Project activity", level: 1 })).toBeVisible({ timeout: PAGE_READY });
  await expect(workspace(page).getByRole("link", { name: "Activity", exact: true })).toHaveAttribute("aria-current", "page");
  const ledger = page.getByRole("region", { name: "Reviewer ledger" });
  await expect(page.getByText("No delegated runs yet", { exact: true })).toBeVisible();
  await expect(ledger).toHaveCount(0);
  await page.getByRole("group", { name: "Filter activity" }).getByRole("button", { name: "Reviewer" }).click();
  await expect(ledger).toBeVisible();
  await expect(page.getByText("No Reviewer runs yet", { exact: true })).toBeVisible();
});

test("legacy Crew hashes redirect to the current workspace destinations", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const cases: readonly { hash: string; expectedHash: RegExp; tab: RegExp; filter?: "Reviewer" | "Watches" }[] = [
    { hash: "#/crew/flow", expectedHash: /#\/crew\/activity$/, tab: /^Activity/ },
    { hash: "#/crew/approvals", expectedHash: /#\/crew\/inbox$/, tab: /^Inbox/ },
    { hash: "#/crew/board", expectedHash: /#\/crew\/activity$/, tab: /^Activity/ },
    { hash: "#/crew/trust", expectedHash: /#\/crew\/team$/, tab: /^Crew$/ },
    { hash: "#/crew/map", expectedHash: /#\/crew\/activity$/, tab: /^Activity/ },
    { hash: "#/crew/review", expectedHash: /#\/crew\/activity\?filter=reviewer$/, tab: /^Activity/, filter: "Reviewer" },
    { hash: "#/crew/background", expectedHash: /#\/crew\/activity\?filter=watches$/, tab: /^Activity/, filter: "Watches" },
  ];
  for (const entry of cases) {
    await page.goto(`${service.page}${entry.hash}`);
    await expect(page).toHaveURL(entry.expectedHash, { timeout: PAGE_READY });
    await expect(workspace(page).getByRole("link", { name: entry.tab })).toHaveAttribute("aria-current", "page");
    if (entry.filter) {
      await expect(page.getByRole("group", { name: "Filter activity" }).getByRole("button", { name: entry.filter, exact: true })).toHaveAttribute("aria-pressed", "true");
    }
    if (entry.filter === "Reviewer") {
      await expect(page.getByText("No Reviewer runs yet", { exact: true })).toBeVisible();
    }
  }
});

test("Needs you renders its empty inbox from the real sources", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const index = read(page, "/api/crew/needs-you");
  const background = new Set<string>();
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() === "GET" && path.startsWith("/api/crew/background")) background.add(path);
  });
  const reads: { path: string; status: number }[] = [];
  page.on("response", (response) => {
    const path = new URL(response.url()).pathname;
    if (response.request().method() === "GET" && path.startsWith("/api/crew/")) reads.push({ path, status: response.status() });
  });
  await page.goto(`${service.page}#/crew/inbox`);
  const inbox = page.locator('section[aria-label="Needs you"]');
  await expect(inbox.getByText("No pending requests", { exact: true })).toBeVisible({ timeout: PAGE_READY });
  await expect(inbox.getByText("When something needs you, it appears here.", { exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "View activity" })).toBeVisible();
  // A complete empty index rules out background reviews and refused starts without
  // fetching every crew's details. Other consumers may still read the flow list.
  const response = await answered(index, "/api/crew/needs-you");
  expect(await response.json()).toMatchObject({ count: 0, items: [] });
  await expect(async () => {
    expect(reads.filter((entry) => entry.status !== 200)).toEqual([]);
    const paths = new Set(reads.map((entry) => entry.path));
    expect([...background]).toEqual([]);
    for (const path of ["/api/crew/approvals/held", "/api/crew/stops", "/api/crew/autopilot/review", "/api/crew/needs-you"]) {
      expect(paths.has(path), `the inbox read ${path}`).toBe(true);
    }
  }).toPass({ timeout: READ_TIMEOUT });
});

test("Review capacity and coverage read their real routes", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const capacity = read(page, "/api/crew/capacity");
  await page.goto(`${service.page}#/preview/crew/capacity-live-settings`);
  const capacityResponse = await answered(capacity, "/api/crew/capacity");
  const state = (await capacityResponse.json()) as CapacityState;
  expect(state.project).toBe(projectId);
  expect(state.settings_saved).toBe(false);
  const unset = page.getByRole("status").filter({ hasText: "No limit is set." });
  await expect(unset.getByRole("button", { name: "Set a limit", exact: true })).toBeVisible({ timeout: PAGE_READY });
  await expect(unset.getByText("No limit is set.", { exact: true })).toBeVisible();
  await expect(page.getByText("How many changes you can review", { exact: true })).toBeVisible();

  const coverage = read(page, "/api/crew/capacity/coverage");
  await page.goto(`${service.page}#/preview/crew/capacity-live-coverage`);
  const coverageResponse = await answered(coverage, "/api/crew/capacity/coverage");
  const line = (await coverageResponse.json()) as ReviewCoverage;
  expect(line.project).toBe(projectId);
  // Provenance has not begun on this device, so every merge is Not measured and nothing is counted as zero.
  expect(line.agent_lines).toBe(0);
  expect(line.began_unix ?? null).toBeNull();
  await expect(page.getByText("Review coverage", { exact: true })).toBeVisible({ timeout: PAGE_READY });
  await expect(page.getByText("No agent-written lines are recorded yet", { exact: true })).toBeVisible();
});

test("the service persists a default Autopilot mode independently of the Crew profile", async () => {
  const before = await service.api<AutopilotModes>("GET", "/api/crew/autopilot");
  expect(before.effective_default).toBe("full");
  expect(before.entries.some((entry) => entry.scope === "default")).toBe(false);
  await service.api("PUT", "/api/crew/autopilot/mode", { scope: "default", mode: "on" });
  const saved = await service.api<AutopilotModes>("GET", "/api/crew/autopilot");
  expect(saved.effective_default).toBe("on");
  expect(saved.entries.find((entry) => entry.scope === "default")?.mode).toBe("on");
});

test("Crew settings saves bot face animations and restores the saved choice after reload", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const path = "/api/crew/settings";
  const initial = read(page, path);
  await page.goto(`${service.page}#/settings/crew`);
  const before = await (await answered(initial, path)).json() as CrewGlobalSettings;
  const labels = { full: "Expressive", reduced: "Subtle", off: "Off" };
  const next = before.bot_animations === "full" ? "reduced" : "full";
  const picker = page.getByRole("tablist", { name: "Bot face animations" });
  const choice = (mode: CrewGlobalSettings["bot_animations"]) =>
    picker.getByRole("tab", { name: labels[mode], exact: true });
  await expect(choice(before.bot_animations)).toHaveAttribute("aria-selected", "true");
  const write = page.waitForResponse((response) =>
    response.request().method() === "PUT" && new URL(response.url()).pathname === path);
  await choice(next).click();
  const response = await answered(write, path);
  expect(response.request().postDataJSON()).toMatchObject({ bot_animations: next });
  const saved = await service.api<CrewGlobalSettings>("GET", path);
  expect(saved.bot_animations).toBe(next);
  expect(saved.default_thread_mode).toBe(before.default_thread_mode);
  const refreshed = read(page, path);
  await page.reload();
  expect(await (await answered(refreshed, path)).json()).toMatchObject({ bot_animations: next });
  await expect(choice(next)).toHaveAttribute("aria-selected", "true", { timeout: PAGE_READY });
});
