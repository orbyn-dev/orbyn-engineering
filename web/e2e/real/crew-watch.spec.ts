import { expect, test } from "@playwright/test";
import type { BackgroundCrew } from "../../src/generated/BackgroundCrew";
import type { BackgroundWatchChanges } from "../../src/generated/BackgroundWatchChanges";
import type { BackgroundWatchStatus } from "../../src/generated/BackgroundWatchStatus";
import type { EngineStatus } from "../../src/generated/EngineStatus";
import { startProject, type Service } from "./service";

/**
 * KC6 (M26), the watch runner against the real service: a background crew whose trigger is a watch runs a fixed
 * command on its schedule with no model call. This spec starts the service's own listener tick, creates a watch whose
 * command fails, and waits for its first check: the check is a baseline (recorded as Failing, never raising), the two
 * watch reads answer it, `#/crew/background` redirects cleanly to Crew Activity, and Crew Inbox stays empty. No engine is installed, so the check running at all proves it
 * made no model call.
 *
 * The one change row a spec can reach here is the person's own switch: turning the watch off writes exactly one
 * `turned_off` row in the same route, while Crew Activity remains empty and clean.
 *
 * What this cannot reach, and why (the parity row says so): a result change row (pass->fail) needs a turn between two
 * `every_hours` windows, where the second window is the next epoch-hour boundary (up to an hour away), and with it the
 * refusals and the template start; a template start needs a confined worker (macOS sandbox-exec or Linux
 * Landlock/bwrap) before any model.
 */

const WINDOW = { width: 1280, height: 792 };
const PAGE_READY = 30_000;
const CHECK_MS = 120_000;
/** A command that prints its last line and fails, in the shell the host runs watch commands with. */
const FAILING_COMMAND = process.platform === "win32" ? "echo boom & exit 1" : "sh -c 'echo boom; exit 1'";

let service: Service;
let projectId: string;

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true, env: { ORBYN_HARNESS_BETA: "0" }, backgroundWatchIntervalSecs: 60 }));
});

test.afterAll(async () => {
  await service?.stop();
});

test("a watch's failing baseline runs its fixed command with no model call, and the page reads it", async ({ page }) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  // With Harness disabled and no external engines, the watch command still runs.
  const engines = await service.api<EngineStatus[]>("GET", "/api/engines");
  expect(engines.every((engine) => engine.installed === false)).toBe(true);

  const crew = await service.api<BackgroundCrew>("POST", "/api/crew/background/create", {
    project_id: projectId,
    name: "Main build",
    template: "fix_failing_ci",
    trigger: { kind: "watch", command: FAILING_COMMAND, every_hours: 1, on_failing: "needs_you" },
    budget: { turns: 10, minutes: 30 },
    daily: { runs: 1, turns: 10 },
    utc_offset_minutes: 0,
  });
  expect((await service.api<BackgroundCrew>("POST", `/api/crew/background/${crew.id}/enable`, {})).enabled).toBe(true);

  // The listener's next pass is one interval away; its first check of this watch is a baseline.
  await expect
    .poll(async () => (await service.api<BackgroundWatchStatus>("GET", `/api/crew/background/${crew.id}/watch`)).baseline_done, { timeout: CHECK_MS, intervals: [500, 1000, 2000] })
    .toBe(true);
  const watch = await service.api<BackgroundWatchStatus>("GET", `/api/crew/background/${crew.id}/watch`);
  expect(watch.state).toBe("failing");
  expect(watch.last_exit_code).toBe(1);
  expect(watch.tail).toContain("boom");
  expect(watch.reason ?? null).toBeNull();
  expect(watch.error_streak).toBe(0);
  const changes = await service.api<BackgroundWatchChanges>("GET", `/api/crew/background/${crew.id}/watch/changes?offset=0&limit=20`);
  expect(changes.total).toBe(1);
  expect(changes.changes[0]).toMatchObject({ kind: "baseline", action: "none", exit_code: 1 });
  // A failing baseline raises nothing: the one needs-you field has no item for it.
  const needs = await service.api<{ count: number }>("GET", "/api/crew/needs-you");
  expect(needs.count).toBe(0);
  // Run now does not start a watch: it has no listener to fire its command.
  const refused = await service.api("POST", `/api/crew/background/${crew.id}/run-now`, {}).then(
    () => {
      throw new Error("Run now started a run for a watch");
    },
    (error: Error) => error.message,
  );
  expect(refused).toContain("403");
  expect(refused).toContain("A watch crew's command runs on its schedule; Run now does not start a run for it.");

  // Legacy #/crew/background redirects to Crew Activity, and a baseline-only watch raises nothing in Inbox.
  await page.goto(`${service.page}#/crew/background`);
  await expect(page).toHaveURL(/#\/crew\/activity(?:\?|$)/, { timeout: PAGE_READY });
  await expect(page.getByRole("heading", { name: "Project activity" })).toBeVisible();
  await expect(page.getByRole("tabpanel", { name: "Activity" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Open the Main build watch" })).toBeVisible({ timeout: PAGE_READY });
  await page.getByRole("group", { name: "Filter activity" }).getByRole("button", { name: "All" }).click();
  await expect(page.getByText("No delegated runs yet")).toBeVisible({ timeout: PAGE_READY });
  await page.goto(`${service.page}#/crew/inbox`);
  await expect(page.getByText("No pending requests", { exact: true })).toBeVisible({ timeout: PAGE_READY });

  // The person turns the watch off through the real route: one `turned_off` change row (action none) is written in
  // the same switch, and the watch's own history serves it.
  expect((await service.api<BackgroundCrew>("POST", `/api/crew/background/${crew.id}/disable`, {})).enabled).toBe(false);
  const after = await service.api<BackgroundWatchChanges>("GET", `/api/crew/background/${crew.id}/watch/changes?offset=0&limit=20`);
  expect(after.total).toBe(2);
  expect(after.changes[0]).toMatchObject({ kind: "turned_off", action: "none", exit_code: null });
  expect(after.changes[1]?.kind).toBe("baseline");

  // Crew Activity remains empty and clean after turning the watch off.
  await page.goto(`${service.page}#/crew/activity`);
  await expect(page.getByText("No delegated runs yet")).toBeVisible({ timeout: PAGE_READY });
});
