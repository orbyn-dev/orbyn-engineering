import { expect, test } from "@playwright/test";
import { existsSync, mkdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { BackgroundCrew } from "../../src/generated/BackgroundCrew";
import type { BackgroundRunDetail } from "../../src/generated/BackgroundRunDetail";
import type { BackgroundWatchChanges } from "../../src/generated/BackgroundWatchChanges";
import type { BackgroundWatchStatus } from "../../src/generated/BackgroundWatchStatus";
import { startProject, type Service } from "./service";

/**
 * KC6 (M26), the whole watch state machine against the real service over three windows:
 * 1. `on_failing: "needs_you"` (all platforms, no engine installed): a passing baseline raises nothing, the pass->fail
 *    change raises one Needs you row, the fail->pass change writes "Passing again" (`action: "resolved"`) and clears
 *    that row, and turning the watch off writes one `turned_off` row.
 * 2. `on_failing: "template"` (macOS-only, stand-in engine): a passing baseline raises nothing and keeps no `run_id`,
 *    the pass->fail change starts the crew's template (`action: "started_template"` with `run_id`), clicking
 *    "Open the run" in the watch panel opens that exact run in the UI, and the fail->pass recovery writes
 *    "Passing again" (`action: "none"`) in both the API history and the UI table.
 *
 * Both tests use the debug-only `watchWindowSecs` (`ORBYN_CREW_WATCH_WINDOW_SECS`) and
 * `devBackgroundWatchIntervalMs` (`ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS`) overrides so three windows complete
 * deterministically in under a minute instead of spanning epoch-hour boundaries.
 */

const WATCH_WINDOW_SECS = 20;
const DEV_WATCH_INTERVAL_MS = 500;
const BASELINE_TIMEOUT_MS = 30_000;
const WINDOW_TIMEOUT_MS = 2 * WATCH_WINDOW_SECS * 1000 + 30_000;
const PAGE_READY = 30_000;

/** Passes while the marker file is absent, fails (with a tail line) while it exists. */
const COMMAND =
  process.platform === "win32"
    ? "if exist .watch-broken (echo boom & exit 1)"
    : "sh -c 'test ! -f .watch-broken || { echo boom; exit 1; }'";

async function createAndEnableWatch(
  service: Service,
  projectId: string,
  name: string,
  onFailing: "needs_you" | "template",
): Promise<BackgroundCrew> {
  const crew = await service.api<BackgroundCrew>(
    "POST",
    "/api/crew/background/create",
    {
      project_id: projectId,
      name,
      template: "fix_failing_ci",
      trigger: {
        kind: "watch",
        command: COMMAND,
        every_hours: 1,
        on_failing: onFailing,
      },
      budget: { turns: 10, minutes: 30 },
      daily: { runs: 1, turns: 10 },
      utc_offset_minutes: 0,
    },
  );
  await service.api("POST", `/api/crew/background/${crew.id}/enable`, {});
  return crew;
}

const watchHelpers = (service: Service, crewId: string) => ({
  read: () =>
    service.api<BackgroundWatchStatus>(
      "GET",
      `/api/crew/background/${crewId}/watch`,
    ),
  history: () =>
    service.api<BackgroundWatchChanges>(
      "GET",
      `/api/crew/background/${crewId}/watch/changes?offset=0&limit=20`,
    ),
  needs: async () =>
    (await service.api<{ count: number }>("GET", "/api/crew/needs-you")).count,
});

test.describe("watch recovery with needs_you", () => {
  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    ({ service, projectId } = await startProject({
      crewPreview: true,
      watchWindowSecs: WATCH_WINDOW_SECS,
      devBackgroundWatchIntervalMs: DEV_WATCH_INTERVAL_MS,
    }));
  });

  test.afterAll(async () => {
    await service?.stop();
  });

  test("a watch passes, fails, passes again and is turned off: one row each, one Needs you row raised and resolved", async ({
    page,
  }) => {
    test.setTimeout(180_000);

    const crew = await createAndEnableWatch(
      service,
      projectId,
      "Main build",
      "needs_you",
    );
    const { read, history, needs } = watchHelpers(service, crew.id);

    // Baseline: passes, raises nothing.
    await expect
      .poll(async () => (await read()).baseline_done, {
        timeout: BASELINE_TIMEOUT_MS,
        intervals: [250, 500, 1000],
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
          timeout: WINDOW_TIMEOUT_MS,
          intervals: [250, 500, 1000],
        })
        .toBe("failing");
      expect((await history()).total).toBe(2);
      expect((await history()).changes[0]).toMatchObject({
        kind: "failing",
        action: "needs_you",
        exit_code: 1,
      });
      expect(await needs()).toBe(1);

      // Window 2: the check is repaired, the watch passes and resolves the raised row.
      rmSync(marker);
      await expect
        .poll(async () => (await read()).state, {
          timeout: WINDOW_TIMEOUT_MS,
          intervals: [250, 500, 1000],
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
    await expect(crews).toBeVisible({ timeout: PAGE_READY });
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
    ).toBeVisible({ timeout: PAGE_READY });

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
});

test.describe("watch recovery with on_failing: template", () => {
  test.skip(
    process.platform !== "darwin",
    "Crew workers are macOS-only in beta",
  );

  let service: Service;
  let projectId: string;
  let previousTmpdir: string | undefined;

  test.beforeAll(async () => {
    previousTmpdir = process.env.TMPDIR;
    // Crew worker confinement rejects paths through macOS's /var -> /private/var symlink.
    process.env.TMPDIR = realpathSync(tmpdir());
    ({ service, projectId } = await startProject({
      crewPreview: true,
      fakeEngines: true,
      watchWindowSecs: WATCH_WINDOW_SECS,
      devBackgroundWatchIntervalMs: DEV_WATCH_INTERVAL_MS,
    }));
    // Background starts use default_engine (falling back to codex first), and the fake Claude engine lists
    // default/fable/haiku without the router's worker tier word ("sonnet"). Register "sonnet" via custom_models
    // so the real background start routes to a confined Claude worker.
    await service.api("PUT", "/api/preferences", {
      values: {
        default_engine: "claude",
        custom_models: [{ engine: "claude", id: "sonnet", label: "Sonnet" }],
      },
    });
    // Worker confinement expects the service's engine config folders to exist.
    for (const name of ["claude", "codex"]) {
      mkdirSync(join(service.dataDir, "..", name), { recursive: true });
    }
  });

  test.afterAll(async () => {
    await service?.stop();
    if (previousTmpdir === undefined) delete process.env.TMPDIR;
    else process.env.TMPDIR = previousTmpdir;
  });

  test("a failing template watch starts a run, Open the run opens that run_id, and recovery writes Passing again with action none", async ({
    page,
  }) => {
    test.setTimeout(180_000);

    const crew = await createAndEnableWatch(
      service,
      projectId,
      "Template build",
      "template",
    );
    const { read, history, needs } = watchHelpers(service, crew.id);

    // 1. Passing baseline raises nothing and has no run_id.
    await expect
      .poll(async () => (await read()).baseline_done, {
        timeout: BASELINE_TIMEOUT_MS,
        intervals: [250, 500, 1000],
      })
      .toBe(true);
    expect((await read()).state).toBe("passing");
    expect(await needs()).toBe(0);
    const baseline = await history();
    expect(baseline.total).toBe(1);
    expect(baseline.changes[0]).toMatchObject({
      kind: "baseline",
      action: "none",
      exit_code: 0,
    });
    expect(baseline.changes[0]?.run_id ?? null).toBeNull();

    // 2. Creating .watch-broken triggers failing at the next window with started_template and a non-null run_id.
    const marker = join(service.repo, ".watch-broken");
    writeFileSync(marker, "x\n");
    let runId: string;
    try {
      await expect
        .poll(async () => (await read()).state, {
          timeout: WINDOW_TIMEOUT_MS,
          intervals: [250, 500, 1000],
        })
        .toBe("failing");
      const failed = await history();
      expect(failed.total).toBe(2);
      expect(failed.changes[0]).toMatchObject({
        kind: "failing",
        action: "started_template",
        exit_code: 1,
      });
      expect(failed.changes[0]?.run_id).toBeTruthy();
      runId = failed.changes[0]!.run_id!;
      expect(await needs()).toBe(0);

      // 3. Clicking "Open the run" in the watch panel opens that exact run_id in the UI.
      await page.goto(`${service.page}#/crew/background`);
      const crews = page.getByRole("table", { name: "Background crews" });
      await expect(crews).toBeVisible({ timeout: PAGE_READY });
      await crews
        .getByRole("row")
        .filter({ hasText: "Template build" })
        .getByRole("button", { name: "Open the Template build watch" })
        .click();
      const panel = page.getByRole("region", { name: "Template build watch" });
      const openRun = panel.getByRole("button", { name: "Open the run" });
      await expect(openRun).toBeVisible({ timeout: PAGE_READY });
      const runFetch = page.waitForResponse(
        (response) =>
          response.request().method() === "GET" &&
          new URL(response.url()).pathname ===
            `/api/crew/background/runs/${encodeURIComponent(runId)}`,
      );
      await openRun.click();
      const runResponse = await runFetch;
      expect(runResponse.status()).toBe(200);
      const detail = (await runResponse.json()) as BackgroundRunDetail;
      expect(detail.run.id).toBe(runId);
      expect(detail.crew_id).toBe(crew.id);
      const runRegion = page.getByRole("region", {
        name: "Template build run",
      });
      await expect(runRegion).toBeVisible({ timeout: PAGE_READY });
      await expect(runRegion.getByText(crew.id, { exact: true })).toBeVisible();

      // 4. Removing .watch-broken triggers "Passing again" (kind: "passing", action: "none") in API and UI.
      rmSync(marker);
      await expect
        .poll(async () => (await read()).state, {
          timeout: WINDOW_TIMEOUT_MS,
          intervals: [250, 500, 1000],
        })
        .toBe("passing");
      const recovered = await history();
      expect(recovered.total).toBe(3);
      expect(recovered.changes[0]).toMatchObject({
        kind: "passing",
        action: "none",
        exit_code: 0,
      });
      expect(recovered.changes[0]?.run_id ?? null).toBeNull();
      expect(recovered.changes[1]).toMatchObject({
        kind: "failing",
        action: "started_template",
        run_id: runId,
      });
      expect(recovered.changes[2]).toMatchObject({
        kind: "baseline",
        action: "none",
      });
      expect(await needs()).toBe(0);

      await runRegion.getByRole("button", { name: "Recent runs" }).click();
      await expect(crews).toBeVisible({ timeout: PAGE_READY });
      await crews
        .getByRole("row")
        .filter({ hasText: "Template build" })
        .getByRole("button", { name: "Open the Template build watch" })
        .click();
      const changesTable = panel.getByRole("table", { name: "Watch changes" });
      await expect(changesTable.getByText("Passing again")).toBeVisible({
        timeout: PAGE_READY,
      });
      await expect(
        changesTable
          .getByRole("row")
          .filter({ hasText: "Passing again" }),
      ).toContainText("Recorded.");
    } finally {
      if (existsSync(marker)) rmSync(marker);
    }
  });
});
