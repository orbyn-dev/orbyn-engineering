import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";
import { LINEAR_STANDIN_TOKEN, startLinearStandIn, type LinearStandIn } from "./tracker-standin";

/**
 * R15 (Linear): a create naming an assignee id Linear does not know, through a real `orbynd` with `ORBYN_ISSUES=1` and the
 * Linear stand-in behind the debug-only `ORBYN_E2E_TRACKER_ORIGIN_LINEAR`. No browser: `service.api` on loopback.
 *
 * Stand-in: Linear itself. For `OrbynIssueCreate` with an `assigneeId` that is no member it answers HTTP 200 with an
 * `errors` entry of type `invalid input` and stores nothing, the shape Linear documents for an input it rejects (the stand-in
 * is modelled on that documentation, not captured from a real Linear).
 *
 * Asserted: Linear was asked exactly one create, nothing was stored, and the service answers 400 `invalid_input` "Linear did not
 * accept the issue." (core fix #2271), not the 502 "possibly created" it gave before. The stand-in follows Linear's documentation of an
 * `invalid input` error, not a capture from a real Linear.
 * Not covered: a real Linear, a label from another team.
 */

const SCOPE = "ENG";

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

test("an assignee Linear does not know is refused with 400 \"Linear did not accept the issue.\", not reported as a possibly created issue", async () => {
  const stored = linear.state.issues.length;
  const from = linear.requests.length;
  let message = "";
  try {
    await service.api("POST", "/api/issues/item/create", { tracker: "linear", scope: SCOPE, title: "Nobody to assign", assignees: ["00000000-0000-4000-8000-000000000000"] });
  } catch (error) {
    message = (error as Error).message;
  }
  expect(message, "the create must fail").not.toBe("");
  expect(linear.requests.slice(from).filter((request) => request.operation === "OrbynIssueCreate")).toHaveLength(1);
  expect(linear.state.issues).toHaveLength(stored);
  expect(message).not.toContain(LINEAR_STANDIN_TOKEN);
  expect(message, `the service said: ${message}`).not.toContain("possibly created");
  expect(message).toContain("400");
  expect(message).toContain("invalid_input");
  expect(message).toContain("Linear did not accept the issue.");
});
