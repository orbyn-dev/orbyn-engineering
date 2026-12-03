import { randomUUID } from "node:crypto";
import { expect, test } from "@playwright/test";
import { frameEvidence } from "./frame-evidence";
import { startProject, type Service } from "./service";
import { LINEAR_STANDIN_TOKEN, startLinearStandIn, type LinearIssueFixture, type LinearStandIn } from "./tracker-standin";

/**
 * The single-assignee picker on a Linear issue nobody is assigned to, in a browser, through a real `orbynd` (`ORBYN_ISSUES=1`)
 * and the Linear stand-in (`tracker-standin.ts`) behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_LINEAR`. No browser route is
 * mocked. Writes the frame `issue-write-assignee-single-none` to `$ORBYN_FRAME_EVIDENCE_DIR`.
 *
 * Covered: with no current assignee the picker says "Assign one person", offers radios with no Unassign row and none chosen,
 * Apply is disabled until a person is picked, no "replaces" sentence appears for a first pick, and Apply sends one update with that
 * one user id. Not covered: the one and replace states (linear-issue-page.spec.ts) and Unassign (same file).
 */

test.setTimeout(60_000);

const SCOPE = "ENG";
const ANN = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
let service: Service;
let linear: LinearStandIn;

test.beforeAll(async () => {
  linear = await startLinearStandIn();
  ({ service } = await startProject({
    issues: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  await service.api("POST", "/api/issues/trackers/linear/connect", { scope: SCOPE, token: LINEAR_STANDIN_TOKEN });
});
test.afterAll(async () => {
  await service?.stop();
  await linear?.stop();
});

test("an unassigned issue's picker offers no Unassign row, and the first pick is written as one user id", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 1000 });
  const next = linear.state.issues.reduce((max, issue) => Math.max(max, Number(/-(\d+)$/.exec(issue.key)?.[1] ?? 0)), 0) + 1;
  const issue: LinearIssueFixture = {
    id: randomUUID(),
    key: `${SCOPE}-${next}`,
    title: "Nobody has this yet",
    body: "Seeded with no assignee.",
    state: "In Progress",
    labels: [],
    assignee: null,
    author: ANN,
    createdAt: "2026-11-10T00:00:00Z",
    updatedAt: "2026-11-10T00:00:00Z",
    comments: [],
    reactions: [],
  };
  linear.state.issues.push(issue);
  await page.goto(`${service.page}#/issues/linear/${SCOPE}/${issue.key}`);
  await expect(page.getByRole("heading", { name: issue.title, exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("group", { name: "Facts" }).locator(".iss-person")).toHaveCount(0);

  await page.getByRole("button", { name: "Change assignees" }).click();
  const who = page.getByRole("group", { name: "Assign one person" });
  await expect(who.getByRole("radio", { name: "Ann · ann", exact: true })).toBeVisible();
  await expect(who.getByRole("checkbox")).toHaveCount(0);
  await expect(who.getByRole("radio", { name: "Unassign", exact: true })).toHaveCount(0);
  await expect(who.getByRole("radio", { checked: true })).toHaveCount(0);
  await expect(who.getByRole("button", { name: "Apply" })).toBeDisabled();
  await frameEvidence(page, "issue-write-assignee-single-none");

  await who.getByRole("radio", { name: "Ann · ann", exact: true }).check();
  await expect(who).not.toContainText("replaces");
  const from = linear.requests.length;
  const written = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/issues/item/update");
  await who.getByRole("button", { name: "Apply" }).click();
  const update = await written;
  expect(update.status()).toBe(200);
  expect(update.request().postDataJSON()).toEqual({ tracker: "linear", scope: SCOPE, key: issue.key, assignees: [ANN] });
  await expect(page.getByRole("group", { name: "Assign one person" })).toHaveCount(0);
  const mutations = linear.requests.slice(from).filter((request) => request.operation === "OrbynIssueUpdate");
  expect(mutations).toHaveLength(1);
  expect(mutations[0]?.variables).toEqual({ id: issue.id, input: { assigneeId: ANN } });
});
