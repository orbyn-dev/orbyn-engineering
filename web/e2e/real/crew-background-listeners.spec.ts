import { expect, test } from "@playwright/test";
import type { BackgroundCrew } from "../../src/generated/BackgroundCrew";
import type { BackgroundRun } from "../../src/generated/BackgroundRun";
import { execFileSync } from "node:child_process";
import { startProject, type Service } from "./service";

/**
 * KC7 (M27), the `issue_label` and `dependency_update` listeners against the real service and the offline stand-in `gh`
 * (`stand-in-gh.mjs`: `issueEvents` and `dependabotAlerts` in its state). Five listener passes, 60 seconds apart (the service's
 * shortest interval), read only through the service's own routes: `gh` calls (one issue-events read per pass), the audit log,
 * the crews' runs and the Needs you count.
 *
 * What is observed: detection (only the crew's label, open issues, no pull requests), the baseline on the first pass (events
 * and alerts already there claim and start nothing), first-write-wins claims (a claimed event is never tried again), one start
 * per crew per pass (the second new event waits one pass), the `ecosystem` filter, and the refusal audit
 * (`crew.background.listener.refused`) a firing leaves on this Linux box, where every Crew worker start is refused by host
 * confinement. A tracker that cannot answer (events feed or alerts failing) writes no refusal.
 *
 * Real GitHub feed shapes were read once, by hand, from the one private scratch repository kinqsradio/orbyn-m27-listener-test (its
 * issue `labeled` events, and its open Dependabot alerts, whose real answer is listed in the note below); this spec never calls it.
 *
 * What is not observed, and is said so: a run that really starts (that needs a confined macOS or Linux worker); a real tracker. The feed shapes
 * below are copied from the private scratch repository kinqsradio/orbyn-m27-listener-test (read with the real `gh`, never by
 * this spec: the box has no `gh`). The stand-in's alerts route answers as real GitHub does: cursor pages with a `Link: rel="next"`
 * header (read with `gh api -i`) and HTTP 400 for the `page` parameter, which the service no longer sends (#2687).
 */

const PASS_MS = 60_000;
const LABEL = "m27-listen";

/** One `labeled` event as the real issue events feed carries it (only the fields the service reads, plus the issue's state). */
const labeled = (id: number, issue: number, label = LABEL, extra: Record<string, unknown> = {}) => ({
  id,
  event: "labeled",
  label: { name: label, color: "0e8a16" },
  issue: { number: issue, state: "open", ...extra },
});
const alert = (number: number, ecosystem: string) => ({ number, state: "open", dependency: { package: { ecosystem, name: `pkg-${number}` } } });

let service: Service;
let projectId: string;

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true, fakeEngines: true, forge: true, issues: true, backgroundWatchIntervalSecs: 60 }));
  // The reader names a project's tracker from its origin remote, which must be a GitHub URL (nothing here fetches from it).
  execFileSync("git", ["remote", "set-url", "origin", "https://github.com/o/r.git"], { cwd: service.repo });
  // The project's own tracker: GitHub's `o/r`, which its origin remote names (the stand-in `gh` answers for it).
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});

test.afterAll(async () => {
  await service?.stop();
});

const calls = (needle: string) => service.ghCalls().filter((args) => args.some((arg) => arg.endsWith(needle))).length;

/** Waits for pass `n` to have read everything it reads, then a moment for its writes; the next pass is a minute later. */
async function afterPass(n: number): Promise<void> {
  await expect.poll(() => calls("issues/events"), { timeout: PASS_MS * 2, intervals: [500, 1000] }).toBeGreaterThanOrEqual(n);
  await expect.poll(() => calls("issues/events"), { timeout: PASS_MS * 2, intervals: [500, 1000] }).toBeGreaterThanOrEqual(n);
  await expect.poll(() => calls("dependabot/alerts"), { timeout: PASS_MS, intervals: [500, 1000] }).toBeGreaterThanOrEqual(n * 2);
  await new Promise((done) => setTimeout(done, 4000));
}

async function refusals(): Promise<Record<string, { listener: string; reason: string }[]>> {
  const rows = await service.api<{ action: string; target: string; actor: string; detail: { listener: string; reason: string } }[]>("GET", "/api/audit?limit=500");
  const by: Record<string, { listener: string; reason: string }[]> = {};
  for (const row of rows.filter((row) => row.action === "crew.background.listener.refused")) {
    expect(row.actor).toBe("crew");
    (by[row.target] ??= []).push(row.detail);
  }
  return by;
}

/**
 * Waits until the refusal audit holds exactly `want` rows per crew. A firing's start (engine probes, git) takes the service a moment
 * per crew, a fixed second or two on an idle machine and seconds on a loaded one, and the crews fire one after another in a pass, so
 * a read a fixed time after the pass's last `gh` call can see only the first crew's row. Rows are written by the pass itself, so a
 * count that stays under `want` for 30 seconds is a real miss and fails with what it saw.
 */
async function refusalsReach(want: Record<string, number>): Promise<Record<string, { listener: string; reason: string }[]>> {
  const counts = async () => Object.fromEntries(Object.entries(await refusals()).map(([crew, rows]) => [crew, rows.length]));
  await expect.poll(counts, { timeout: 30_000, intervals: [500, 1000] }).toEqual(want);
  return refusals();
}

async function makeCrew(name: string, trigger: Record<string, unknown>): Promise<BackgroundCrew> {
  const crew = await service.api<BackgroundCrew>("POST", "/api/crew/background/create", {
    project_id: projectId,
    name,
    template: "fix_failing_ci",
    trigger,
    budget: { turns: 10, minutes: 30 },
    daily: { runs: 5, turns: 10 },
    utc_offset_minutes: 0,
  });
  await service.api("POST", `/api/crew/background/${crew.id}/enable`, {});
  return crew;
}

test("issue-label and dependency-update crews baseline, claim, start once per pass and leave the refusal audit", async () => {
  test.setTimeout(PASS_MS * 7);
  // Events newest first, as GitHub answers: two for the crew's label, one for another label, a pull request's and a closed issue's.
  service.ghEdit(0, {
    issueEvents: [
      labeled(105, 31, LABEL, { state: "closed" }),
      labeled(104, 30, LABEL, { pull_request: { url: "x" } }),
      labeled(103, 9, "bug"),
      labeled(102, 12),
      labeled(101, 7),
    ],
    dependabotAlerts: [alert(1, "npm"), alert(2, "rust")],
  });
  const needsBefore = (await service.api<{ count: number }>("GET", "/api/crew/needs-you")).count;
  const labelCrew = await makeCrew("Labelled issues", { kind: "issue_label", label: LABEL });
  const allDeps = await makeCrew("Every dependency", { kind: "dependency_update" });
  const npmDeps = await makeCrew("npm only", { kind: "dependency_update", ecosystem: "npm" });
  const crews = [labelCrew.id, allDeps.id, npmDeps.id];
  const runs = async () => (await Promise.all(crews.map((id) => service.api<{ runs?: BackgroundRun[] } | BackgroundRun[]>("GET", `/api/crew/background/${id}/runs`)))).map((value) => (Array.isArray(value) ? value.length : (value.runs ?? []).length));

  // Pass 1: the baseline. Everything already in the feeds is claimed; nothing starts and nothing is refused.
  await afterPass(1);
  expect(await refusals()).toEqual({});
  expect(await runs()).toEqual([0, 0, 0]);

  // Pass 2: the same issue is labelled again (a new event id) and a second issue; two new alerts. Each crew attempts ONE start,
  // and on this machine the start is refused, so each leaves one audit row.
  service.ghEdit(0, {
    issueEvents: [labeled(107, 8), labeled(106, 7), labeled(105, 31, LABEL, { state: "closed" }), labeled(104, 30, LABEL, { pull_request: { url: "x" } }), labeled(103, 9, "bug"), labeled(102, 12), labeled(101, 7)],
    dependabotAlerts: [alert(1, "npm"), alert(2, "rust"), alert(3, "npm"), alert(4, "rust")],
  });
  await afterPass(2);
  let rows = await refusalsReach({ [labelCrew.id]: 1, [allDeps.id]: 1, [npmDeps.id]: 1 });
  // Host confinement refuses the worker start; the audit row carries the fixed word `not_allowed`, never the refusal's own text, and no run is kept.
  expect(Object.values(rows).flat().every((row) => row.reason === "not_allowed")).toBe(true);
  expect(await runs()).toEqual([0, 0, 0]);
  expect(Object.keys(rows).sort()).toEqual([...crews].sort());
  expect(rows[labelCrew.id]).toHaveLength(1);
  expect(rows[allDeps.id]).toHaveLength(1);
  expect(rows[npmDeps.id]).toHaveLength(1);
  expect(rows[labelCrew.id]![0]).toMatchObject({ listener: "issue_label" });
  expect(rows[allDeps.id]![0]).toMatchObject({ listener: "dependency_update" });

  // Pass 3: nothing new in the feeds. The event and alert the crews did not reach yet fire (one per crew); what was claimed in pass 2
  // does not fire again (first write wins, nothing is retried); the npm-only crew has nothing left in its ecosystem.
  await afterPass(3);
  rows = await refusalsReach({ [labelCrew.id]: 2, [allDeps.id]: 2, [npmDeps.id]: 1 });
  expect(rows[labelCrew.id]).toHaveLength(2);
  expect(rows[allDeps.id]).toHaveLength(2);
  expect(rows[npmDeps.id]).toHaveLength(1);

  // Pass 4: everything is claimed. No new row, however many passes read the same feeds.
  await afterPass(4);
  rows = await refusals();
  expect([rows[labelCrew.id]?.length, rows[allDeps.id]?.length, rows[npmDeps.id]?.length]).toEqual([2, 2, 1]);

  // Pass 5: a tracker that cannot answer is not a refusal. The events feed fails (the label-set path answers: its first pass for
  // the label is a baseline, so nothing fires) and the alerts feed fails (no baseline, no event), though a new alert exists.
  service.ghEdit(0, {
    issueEventsError: "gh: Not Found (HTTP 404)",
    dependabotError: "gh: Resource not accessible by personal access token (HTTP 403)",
    dependabotAlerts: [alert(1, "npm"), alert(2, "rust"), alert(3, "npm"), alert(4, "rust"), alert(5, "npm")],
  });
  await afterPass(5);
  rows = await refusals();
  expect([rows[labelCrew.id]?.length, rows[allDeps.id]?.length, rows[npmDeps.id]?.length]).toEqual([2, 2, 1]);
  expect(service.ghCalls().some((args) => args.includes("issue") && args.includes("list") && args.includes(LABEL))).toBe(true);

  // The Needs you count never moved: a listener firing refused on this machine raises no row of its own.
  expect((await service.api<{ count: number }>("GET", "/api/crew/needs-you")).count).toBe(needsBefore);
  expect(await runs()).toEqual([0, 0, 0]);
});
