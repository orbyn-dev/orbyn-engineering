import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, statfsSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { BackgroundCrew } from "../../src/generated/BackgroundCrew";
import type { BackgroundWatchChange } from "../../src/generated/BackgroundWatchChange";
import type { BackgroundWatchChanges } from "../../src/generated/BackgroundWatchChanges";
import { startProject, type Service } from "./service";

/**
 * KC6 (M26), the refused template start against the real service: a watch with `on_failing` `template` that turns
 * failing asks for a start, the start is refused, and the failing change row keeps the refusal's fixed code and
 * sentence (`reason_code`, `reason`) with action `needs_you`. Each sentence is asserted once, from the real read
 * `GET /api/crew/background/{id}/watch/changes`, and surfaced in Crew Inbox and Crew Activity where applicable.
 *
 * Reachable on a real service, and how each is produced:
 * - `no_engine`: the bare service disables Harness and has no external engines.
 * - `disk_low`: the service has a stand-in engine (a start asks for a ready one first) and a floor set 100 GB above the free
 *   space of the volume under the fixture's temp folder; the guard refuses after the engine check.
 * - `not_allowed`: the watch's own command waits for the spec, which turns the watch off through the real route while
 *   the check runs; the tick re-reads the crew before the start and the start refuses a crew that is off.
 * - `refused` (the fallback): a project whose Git has no commit yet gives "no files committed", which has no code of
 *   its own. The start reaches it after the engine check, so this one needs the stand-in engine too.
 *
 * Not asserted here, and why:
 * - `folder_untrusted` is unit-only: an untrusted folder only gives could_not_run before any start, and a start
 *   would see it only if trust were revoked between the tick and the start, which no route does.
 * - `crew_gone` is unit-only: it needs a hard-deleted project row (removing a project only tombstones it, and the
 *   start then says `refused`).
 * - `run_in_progress` is covered on the macOS run: it needs a started run still running at the next failing change.
 *
 * The service shortens a watch's window to 60 seconds (`watchWindowSecs`, a debug-build override) and ticks every
 * 60 seconds, so the baseline and the pass-to-fail change are one tick apart and a run takes a few minutes.
 */

const MINUTE = 60_000;
const WAIT_MS = 5 * MINUTE;
const BASELINE_MS = 150_000;
const PAGE_READY = 30_000;
const FLOOR_MARGIN_GB = 100;
const GIB = 1024 ** 3;
const WINDOW = { width: 1280, height: 792 };

const SENTENCES = {
  no_engine: "No engine is set up for this template. Choose one in Settings.",
  disk_low: "Not started: not enough free space. Free space and try again.",
  not_allowed: "Your settings do not allow this start.",
  refused: "The start was refused. Open the run list for details.",
} as const;

/** Passes while its marker file is absent, fails with a tail line once the spec creates it. */
const failsWhen = (marker: string) => `sh -c 'test ! -f ${marker} || { echo boom; exit 1; }'`;
/** The same, but once failing it says so and waits for the spec to remove the hold file, so the spec can act mid-check. */
const holdsWhen = (marker: string, entered: string, hold: string) =>
  `sh -c 'test ! -f ${marker} || { touch ${entered}; while test -f ${hold}; do sleep 1; done; echo boom; exit 1; }'`;

interface Watched {
  service: Service;
  crew: BackgroundCrew;
  name: string;
  code: keyof typeof SENTENCES;
}

let bare: Service;
let bareProject: string;
let staged: Service;
let stagedProject: string;
let unborn: { dir: string } | undefined;

test.beforeAll(async () => {
  ({ service: bare, projectId: bareProject } = await startProject({ crewPreview: true, env: { ORBYN_HARNESS_BETA: "0" }, backgroundWatchIntervalSecs: 60, watchWindowSecs: 60 }));
  ({ service: staged, projectId: stagedProject } = await startProject({ crewPreview: true, fakeEngines: true, backgroundWatchIntervalSecs: 60, watchWindowSecs: 60 }));
});

test.afterAll(async () => {
  await bare?.stop();
  await staged?.stop();
  if (unborn) rmSync(unborn.dir, { recursive: true, force: true });
});

async function watch(service: Service, project: string, name: string, command: string): Promise<BackgroundCrew> {
  const crew = await service.api<BackgroundCrew>("POST", "/api/crew/background/create", {
    project_id: project,
    name,
    template: "fix_failing_ci",
    trigger: { kind: "watch", command, every_hours: 1, on_failing: "template" },
    budget: { turns: 10, minutes: 30 },
    daily: { runs: 1, turns: 10 },
    utc_offset_minutes: 0,
  });
  expect((await service.api<BackgroundCrew>("POST", `/api/crew/background/${crew.id}/enable`, {})).enabled).toBe(true);
  return crew;
}

const changesOf = (service: Service, crew: BackgroundCrew) =>
  service.api<BackgroundWatchChanges>("GET", `/api/crew/background/${crew.id}/watch/changes?offset=0&limit=20`);

/** Each failing change row keeps the code and the one sentence core owns, with action needs_you and no run. */
async function expectRows(watched: Watched[]): Promise<void> {
  for (const { service, crew, code, name } of watched) {
    let failing: BackgroundWatchChange | undefined;
    await expect
      .poll(async () => (failing = (await changesOf(service, crew)).changes.find((change) => change.kind === "failing")), { timeout: WAIT_MS, intervals: [2000, 5000], message: name })
      .toBeDefined();
    expect(failing, name).toMatchObject({ kind: "failing", action: "needs_you", exit_code: 1, reason_code: code, reason: SENTENCES[code] });
    expect(failing?.run_id ?? null, name).toBeNull();
  }
}

/** Crew Inbox draws enabled failing watches (`watch_failing`), and Crew Activity draws stopped disk-low template runs. */
async function expectPages(page: Page, watched: Watched[]): Promise<void> {
  for (const { service, code, name } of watched) {
    // Disabled watches (`not_allowed`) are intentionally excluded from `watch_raised` in `/api/crew/needs-you`.
    if (code !== "not_allowed") {
      const inboxUrl = `${service.page}#/crew/inbox`;
      if (page.url() === inboxUrl) await page.reload();
      else await page.goto(inboxUrl);
      const inbox = page.getByRole("region", { name: "Needs you" });
      await expect(inbox).toBeVisible({ timeout: PAGE_READY });
      await expect(inbox).toContainText(`Watch failing: ${name}`, { timeout: PAGE_READY });
    }
    if (code === "disk_low") {
      await page.goto(`${service.page}#/crew/activity`);
      const activity = page.getByRole("list", { name: "Crew activity" });
      await expect(activity).toBeVisible({ timeout: PAGE_READY });
      const row = activity.getByRole("listitem").filter({ hasText: name });
      await expect(row).toContainText("Failed");
    }
  }
}

test("each reachable refused template start keeps its fixed code and sentence on the failing change row", async ({ page }) => {
  test.setTimeout(15 * MINUTE);
  await page.setViewportSize(WINDOW);

  // The floor sits above this volume's free space, so the disk guard refuses whatever the machine's disk is.
  const volume = statfsSync(staged.repo);
  const freeGb = (Number(volume.bavail) * Number(volume.bsize)) / GIB;
  await staged.api("PUT", "/api/preferences", { values: { crew_min_free_gb: Math.ceil(freeGb) + FLOOR_MARGIN_GB } });

  // No engine is installed on the bare service, and the stand-in is on the other.
  expect((await bare.api<{ installed: boolean }[]>("GET", "/api/engines")).every((engine) => engine.installed === false)).toBe(true);

  const hold = { marker: ".broken-off", entered: ".entered-off", hold: ".hold-off" };
  const watched: Watched[] = [
    { service: bare, name: "No engine", code: "no_engine", crew: await watch(bare, bareProject, "No engine", failsWhen(".broken-engine")) },
    { service: bare, name: "Switched off", code: "not_allowed", crew: await watch(bare, bareProject, "Switched off", holdsWhen(hold.marker, hold.entered, hold.hold)) },
    { service: staged, name: "Low disk", code: "disk_low", crew: await watch(staged, stagedProject, "Low disk", failsWhen(".broken-disk")) },
  ];
  const marks: [Service, string][] = [
    [bare, ".broken-engine"],
    [bare, hold.marker],
    [staged, ".broken-disk"],
  ];

  // The first check of each is a baseline that passes and starts nothing.
  for (const { service, crew } of watched) {
    await expect
      .poll(async () => (await service.api<{ baseline_done: boolean }>("GET", `/api/crew/background/${crew.id}/watch`)).baseline_done, { timeout: BASELINE_MS, intervals: [1000, 2000, 5000] })
      .toBe(true);
    expect((await changesOf(service, crew)).total).toBe(1);
  }

  // Every check breaks before the next window opens; the one that waits is held until the spec has turned its watch off.
  for (const [service, marker] of marks) writeFileSync(join(service.repo, marker), "x\n");
  writeFileSync(join(bare.repo, hold.hold), "x\n");
  const switchedOff = watched[1]!;
  try {
    await expect.poll(() => existsSync(join(bare.repo, hold.entered)), { timeout: WAIT_MS, intervals: [2000, 5000] }).toBe(true);
    expect((await bare.api<BackgroundCrew>("POST", `/api/crew/background/${switchedOff.crew.id}/disable`, {})).enabled).toBe(false);
  } finally {
    rmSync(join(bare.repo, hold.hold), { force: true });
  }

  await expectRows(watched);
  await expectPages(page, watched);

  // The refused start of an unborn project last: the page lists the crews of the project it opens on, which is this newest one,
  // so its watch is read after the others' pages.
  const dir = mkdtempSync(join(tmpdir(), "orbyn-watch-unborn-"));
  unborn = { dir };
  execFileSync("git", ["init", "-q", dir]);
  const project = (await staged.api<{ id: string }>("POST", "/api/projects/add", { path: dir })).id;
  await staged.api("POST", `/api/projects/${project}/trust`);
  const nothing: Watched = { service: staged, name: "Nothing committed", code: "refused", crew: await watch(staged, project, "Nothing committed", failsWhen(".broken-unborn")) };
  await expect
    .poll(async () => (await staged.api<{ baseline_done: boolean }>("GET", `/api/crew/background/${nothing.crew.id}/watch`)).baseline_done, { timeout: BASELINE_MS, intervals: [1000, 2000, 5000] })
    .toBe(true);
  writeFileSync(join(dir, ".broken-unborn"), "x\n");
  await expectRows([nothing]);
  await expectPages(page, [nothing]);

  for (const [service, marker] of marks) rmSync(join(service.repo, marker), { force: true });
  rmSync(join(bare.repo, hold.entered), { force: true });
});
