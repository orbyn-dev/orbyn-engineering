import { expect, test } from "@playwright/test";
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
 * `GET /api/crew/background/{id}/watch/changes`, and then as the watch page draws it.
 *
 * Reachable on a real service, and how each is produced:
 * - `no_engine`: the default service has no engine installed, so the start says so.
 * - `disk_low`: the service has a stand-in engine (a start asks for a ready one first) and a 500 GB floor, which the
 *   volume under the fixture's temp folder is smaller than; the guard refuses after the engine check.
 * - `not_allowed`: the watch's own command waits for the spec, which turns the watch off through the real route while
 *   the check runs; the tick re-reads the crew before the start and the start refuses a crew that is off.
 * - `refused` (the fallback): a project whose Git has no commit yet gives "no files committed", which has no code of
 *   its own. The start reaches it after the engine check, so this one needs the stand-in engine too.
 *
 * Not reachable here: `folder_untrusted` (an untrusted folder only gives could_not_run before any start, and no route
 * revokes trust mid-check), `run_in_progress` (needs a started run still running at the next failing change, which a
 * template start does on macOS only, three windows later) and `crew_gone` (a deleted crew reads no on_failing, so
 * nothing is asked to start, and its rows go with it). The parity row says why.
 *
 * A watch checks once per `every_hours` window and the second window is the next epoch-hour boundary, with no clock
 * knob in the service, so this runs only when that boundary is 3 to 8 minutes away and skips otherwise. Set
 * `ORBYN_E2E_WATCH_MAX_WAIT_MIN` (up to 58) to wait for a farther one. One run takes the minutes to the boundary plus
 * about two.
 */

const MINUTE = 60_000;
const HOUR_MS = 60 * MINUTE;
const MIN_WAIT_MS = 3 * MINUTE;
const MAX_WAIT_MS = Math.min(58, Number(process.env.ORBYN_E2E_WATCH_MAX_WAIT_MIN ?? 8)) * MINUTE;
const SLACK_MS = 4 * MINUTE;
const BASELINE_MS = 150_000;
const PAGE_READY = 30_000;
const FLOOR_GB = 500;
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
let unborn: { project: string; dir: string } | undefined;

test.beforeAll(async () => {
  ({ service: bare, projectId: bareProject } = await startProject({ crewPreview: true, backgroundWatchIntervalSecs: 60 }));
  ({ service: staged, projectId: stagedProject } = await startProject({ crewPreview: true, fakeEngines: true, backgroundWatchIntervalSecs: 60 }));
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

test("each reachable refused template start keeps its fixed code and sentence on the failing change row", async ({ page }) => {
  const toBoundary = HOUR_MS - (Date.now() % HOUR_MS);
  test.skip(toBoundary > MAX_WAIT_MS || toBoundary < MIN_WAIT_MS, `The next epoch-hour boundary is ${(toBoundary / MINUTE).toFixed(1)} minutes away; start this ${MIN_WAIT_MS / MINUTE} to ${MAX_WAIT_MS / MINUTE} minutes before it.`);
  test.setTimeout(toBoundary + 12 * MINUTE);
  await page.setViewportSize(WINDOW);

  // The floor sits above any volume the box has, so the disk guard can refuse; read the volume first so a bigger one
  // fails here with its own message instead of turning the disk row into a false pass.
  await staged.api("PUT", "/api/preferences", { values: { crew_min_free_gb: FLOOR_GB } });
  const volume = statfsSync(staged.repo);
  const freeBytes = Number(volume.bavail) * Number(volume.bsize);
  expect(freeBytes, `the fixture volume holds ${(freeBytes / GIB).toFixed(1)} GB free; a ${FLOOR_GB} GB floor needs a smaller volume to refuse`).toBeLessThan(FLOOR_GB * GIB);

  // A project whose Git has no commit yet.
  const dir = mkdtempSync(join(tmpdir(), "orbyn-watch-unborn-"));
  unborn = { project: "", dir };
  execFileSync("git", ["init", "-q", dir]);
  unborn.project = (await staged.api<{ id: string }>("POST", "/api/projects/add", { path: dir })).id;
  await staged.api("POST", `/api/projects/${unborn.project}/trust`);

  // No engine is installed on the bare service, and the stand-in is on the other.
  expect((await bare.api<{ installed: boolean }[]>("GET", "/api/engines")).every((engine) => engine.installed === false)).toBe(true);

  const hold = { marker: ".broken-off", entered: ".entered-off", hold: ".hold-off" };
  const watched: Watched[] = [
    { service: bare, name: "No engine", code: "no_engine", crew: await watch(bare, bareProject, "No engine", failsWhen(".broken-engine")) },
    { service: bare, name: "Switched off", code: "not_allowed", crew: await watch(bare, bareProject, "Switched off", holdsWhen(hold.marker, hold.entered, hold.hold)) },
    { service: staged, name: "Low disk", code: "disk_low", crew: await watch(staged, stagedProject, "Low disk", failsWhen(".broken-disk")) },
    { service: staged, name: "Nothing committed", code: "refused", crew: await watch(staged, unborn.project, "Nothing committed", failsWhen(".broken-unborn")) },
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
  writeFileSync(join(unborn.dir, ".broken-unborn"), "x\n");
  writeFileSync(join(bare.repo, hold.hold), "x\n");
  const switchedOff = watched[1]!;
  try {
    await expect.poll(() => existsSync(join(bare.repo, hold.entered)), { timeout: toBoundary + SLACK_MS, intervals: [2000, 5000] }).toBe(true);
    expect((await bare.api<BackgroundCrew>("POST", `/api/crew/background/${switchedOff.crew.id}/disable`, {})).enabled).toBe(false);
  } finally {
    rmSync(join(bare.repo, hold.hold), { force: true });
  }

  // Each failing change row keeps the code and the one sentence core owns, with action needs_you and no run.
  for (const { service, crew, code, name } of watched) {
    let failing: BackgroundWatchChange | undefined;
    await expect
      .poll(async () => (failing = (await changesOf(service, crew)).changes.find((change) => change.kind === "failing")), { timeout: SLACK_MS, intervals: [2000, 5000], message: name })
      .toBeDefined();
    expect(failing, name).toMatchObject({ kind: "failing", action: "needs_you", exit_code: 1, reason_code: code, reason: SENTENCES[code] });
    expect(failing?.run_id ?? null, name).toBeNull();
  }

  // The page draws the same sentence from that row.
  for (const { service, crew, code, name } of watched) {
    await page.goto(`${service.page}#/crew/background`);
    const crews = page.getByRole("table", { name: "Background crews" });
    await expect(crews).toBeVisible({ timeout: PAGE_READY });
    await crews.getByRole("row").filter({ hasText: name }).getByRole("button", { name: `Open the ${crew.name} watch` }).click();
    const panel = page.getByRole("region", { name: `${crew.name} watch` });
    await expect(panel.getByRole("table", { name: "Watch changes" })).toContainText(SENTENCES[code], { timeout: PAGE_READY });
  }

  for (const [service, marker] of marks) rmSync(join(service.repo, marker), { force: true });
  rmSync(join(unborn.dir, ".broken-unborn"), { force: true });
  rmSync(join(bare.repo, hold.entered), { force: true });
});
