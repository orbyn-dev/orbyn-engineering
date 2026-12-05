import { expect, test } from "@playwright/test";
import { existsSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { BackgroundCrew } from "../../src/generated/BackgroundCrew";
import type { BackgroundWatchChanges } from "../../src/generated/BackgroundWatchChanges";
import type { BackgroundWatchStatus } from "../../src/generated/BackgroundWatchStatus";
import { startProject, type Service } from "./service";

/**
 * KC6 (M26), the whole watch state machine against the real service over three windows: a passing baseline raises
 * nothing, the pass->fail change raises one Needs you row, the fail->pass change writes "Passing again" and resolves
 * that row, and turning the watch off writes one `turned_off` row. No model is asked and no engine is installed.
 *
 * A watch checks once per `every_hours` window and the windows are epoch-hour aligned, so this spec spans two
 * boundaries (about 70 minutes) and runs only when the first boundary is at most `MAX_WAIT_MS` away; otherwise it
 * skips. It is a one-off box run, not a suite spec: start it a few minutes before an hour.
 */

const HOUR_MS = 3_600_000;
const MAX_WAIT_MS = 8 * 60_000;
const SLACK_MS = 150_000;

/** Passes while the marker file is absent, fails (with a tail line) while it exists. */
const COMMAND =
  process.platform === "win32"
    ? "if exist .watch-broken (echo boom & exit 1)"
    : "sh -c 'test ! -f .watch-broken || { echo boom; exit 1; }'";

let service: Service;
let projectId: string;

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({
    crewPreview: true,
    backgroundWatchIntervalSecs: 60,
  }));
});

test.afterAll(async () => {
  await service?.stop();
});

test("a watch passes, fails, passes again and is turned off: one row each, one Needs you row raised and resolved", async ({
  page,
}) => {
  const toBoundary = HOUR_MS - (Date.now() % HOUR_MS);
  test.skip(
    toBoundary > MAX_WAIT_MS,
    `The next epoch-hour boundary is ${Math.round(toBoundary / 60_000)} minutes away; start this within ${MAX_WAIT_MS / 60_000} minutes of it.`,
  );
  test.setTimeout(toBoundary + HOUR_MS + 8 * 60_000);

  const crew = await service.api<BackgroundCrew>(
    "POST",
    "/api/crew/background/create",
    {
      project_id: projectId,
      name: "Main build",
      template: "fix_failing_ci",
      trigger: {
        kind: "watch",
        command: COMMAND,
        every_hours: 1,
        on_failing: "needs_you",
      },
      budget: { turns: 10, minutes: 30 },
      daily: { runs: 1, turns: 10 },
      utc_offset_minutes: 0,
    },
  );
  await service.api("POST", `/api/crew/background/${crew.id}/enable`, {});
  const read = () =>
    service.api<BackgroundWatchStatus>(
      "GET",
      `/api/crew/background/${crew.id}/watch`,
    );
  const history = () =>
    service.api<BackgroundWatchChanges>(
      "GET",
      `/api/crew/background/${crew.id}/watch/changes?offset=0&limit=20`,
    );
  const needs = async () =>
    (await service.api<{ count: number }>("GET", "/api/crew/needs-you")).count;

  // Baseline: passes, raises nothing.
  await expect
    .poll(async () => (await read()).baseline_done, {
      timeout: 150_000,
      intervals: [1000, 2000, 5000],
    })
    .toBe(true);
  expect((await read()).state).toBe("passing");
  expect(await needs()).toBe(0);

  // Window 1: the check is broken, the watch fails and raises once.
  const marker = join(service.repo, ".watch-broken");
  writeFileSync(marker, "x\n");
  try {
    await expect
      .poll(async () => (await read()).state, {
        timeout: toBoundary + SLACK_MS,
        intervals: [5000, 10_000],
      })
      .toBe("failing");
    expect((await history()).total).toBe(2);
    expect((await history()).changes[0]).toMatchObject({
      kind: "failing",
      action: "needs_you",
      exit_code: 1,
    });
    expect(await needs()).toBe(1);

    // Window 2, an hour later: the check is repaired, the watch passes and resolves the raised row.
    rmSync(marker);
    await expect
      .poll(async () => (await read()).state, {
        timeout: HOUR_MS + SLACK_MS,
        intervals: [10_000, 30_000],
      })
      .toBe("passing");
    const changes = await history();
    expect(changes.total).toBe(3);
    expect(changes.changes[0]).toMatchObject({
      kind: "passing",
      action: "resolved",
      exit_code: 0,
    });
    expect(changes.changes[1]).toMatchObject({
      kind: "failing",
      action: "needs_you",
    });
    expect(changes.changes[2]).toMatchObject({
      kind: "baseline",
      action: "none",
    });
    expect(await needs()).toBe(0);
  } finally {
    if (existsSync(marker)) rmSync(marker);
  }

  // The page draws the recovery row.
  await page.goto(`${service.page}#/crew/background`);
  const crews = page.getByRole("table", { name: "Background crews" });
  await expect(crews).toBeVisible({ timeout: 30_000 });
  await crews
    .getByRole("row")
    .filter({ hasText: "Main build" })
    .getByRole("button", { name: "Open the Main build watch" })
    .click();
  const panel = page.getByRole("region", { name: "Main build watch" });
  await expect(
    panel
      .getByRole("table", { name: "Watch changes" })
      .getByText("Passing again"),
  ).toBeVisible({ timeout: 30_000 });

  // Turning it off writes one more row and no more checks.
  await service.api("POST", `/api/crew/background/${crew.id}/disable`, {});
  const off = await history();
  expect(off.total).toBe(4);
  expect(off.changes[0]).toMatchObject({ kind: "turned_off", action: "none" });
  expect(await needs()).toBe(0);
  const engines = await service.api<{ installed: boolean }[]>(
    "GET",
    "/api/engines",
  );
  expect(engines.every((engine) => engine.installed === false)).toBe(true);
});
