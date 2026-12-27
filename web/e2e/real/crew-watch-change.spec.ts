import { expect, test } from "@playwright/test";
import { existsSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { BackgroundCrew } from "../../src/generated/BackgroundCrew";
import type { BackgroundWatchChanges } from "../../src/generated/BackgroundWatchChanges";
import type { BackgroundWatchStatus } from "../../src/generated/BackgroundWatchStatus";
import { startProject, type Service } from "./service";

/**
 * KC6 (M26), the watch's one result change against the real service: a watch that passes at its baseline and then
 * fails writes one `failing` change row and raises one Needs you row, with no model call.
 *
 * A watch checks once per `every_hours` window, and the second window is the next epoch-hour boundary, so this spec
 * runs only when that boundary is near (at most `MAX_WAIT_MS` away) and skips otherwise. It reads the clock itself:
 * start it a few minutes before the hour. The pass-to-fail path with `needs_you` runs on any platform; a template
 * start needs a confined worker and is not reached here.
 */

const HOUR_MS = 3_600_000;
const MAX_WAIT_MS = 8 * 60_000;
const SLACK_MS = 150_000;

/** Passes while the marker file is absent, fails (with a tail line) once the spec creates it. */
const COMMAND = process.platform === "win32" ? "if exist .watch-broken (echo boom & exit 1)" : "sh -c 'test ! -f .watch-broken || { echo boom; exit 1; }'";

let service: Service;
let projectId: string;

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true, env: { ORBYN_HARNESS_BETA: "0" }, backgroundWatchIntervalSecs: 60 }));
});

test.afterAll(async () => {
  await service?.stop();
});

test("a watch that passes and then fails writes one failing row and raises one Needs you row", async () => {
  const toBoundary = HOUR_MS - (Date.now() % HOUR_MS);
  test.skip(toBoundary > MAX_WAIT_MS, `The next epoch-hour boundary is ${Math.round(toBoundary / 60_000)} minutes away; start this within ${MAX_WAIT_MS / 60_000} minutes of it.`);
  test.setTimeout(toBoundary + 6 * 60_000);

  const crew = await service.api<BackgroundCrew>("POST", "/api/crew/background/create", {
    project_id: projectId,
    name: "Main build",
    template: "fix_failing_ci",
    trigger: { kind: "watch", command: COMMAND, every_hours: 1, on_failing: "needs_you" },
    budget: { turns: 10, minutes: 30 },
    daily: { runs: 1, turns: 10 },
    utc_offset_minutes: 0,
  });
  await service.api("POST", `/api/crew/background/${crew.id}/enable`, {});
  const read = () => service.api<BackgroundWatchStatus>("GET", `/api/crew/background/${crew.id}/watch`);

  // The first check is the baseline and passes: nothing is raised.
  await expect.poll(async () => (await read()).baseline_done, { timeout: 150_000, intervals: [1000, 2000, 5000] }).toBe(true);
  const baseline = await read();
  expect(baseline.state).toBe("passing");
  expect(baseline.last_exit_code).toBe(0);
  expect((await service.api<{ count: number }>("GET", "/api/crew/needs-you")).count).toBe(0);

  // The check breaks before the next window opens, and the watch sees it at that window's first tick.
  const marker = join(service.repo, ".watch-broken");
  writeFileSync(marker, "x\n");
  try {
    await expect.poll(async () => (await read()).state, { timeout: toBoundary + SLACK_MS, intervals: [5000, 10_000] }).toBe("failing");
    const watch = await read();
    expect(watch.last_exit_code).toBe(1);
    expect(watch.tail).toContain("boom");
    const changes = await service.api<BackgroundWatchChanges>("GET", `/api/crew/background/${crew.id}/watch/changes?offset=0&limit=20`);
    expect(changes.total).toBe(2);
    expect(changes.changes[0]).toMatchObject({ kind: "failing", action: "needs_you", exit_code: 1 });
    expect(changes.changes[1]).toMatchObject({ kind: "baseline", action: "none", exit_code: 0 });
    // One Needs you row, no run started, and no model asked.
    expect((await service.api<{ count: number }>("GET", "/api/crew/needs-you")).count).toBe(1);
    const engines = await service.api<{ installed: boolean }[]>("GET", "/api/engines");
    expect(engines.every((engine) => engine.installed === false)).toBe(true);
  } finally {
    if (existsSync(marker)) rmSync(marker);
  }
});
