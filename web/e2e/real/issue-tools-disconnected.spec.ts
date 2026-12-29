import { expect, test } from "@playwright/test";
import { dirname, join } from "node:path";
import { readForgeState } from "./forge-state";
import { startProject, type Service } from "./service";
import { createIssueToolThread, forgeWrites, repositoryCallsSince, runDecidedIssueTool, runIssueTool } from "./service/issueTools";

/**
 * N24, the disconnected half: a thread whose project has no connected issue tracker calls the issue tools through a real
 * `orbynd` with `ORBYN_ISSUES=1`. The project's origin remote names no tracker (the forge fixture's is a path, which the
 * issue reader does not take for GitHub), so Core has no reader for it and every tool but the thread's own link list
 * answers the one refusal. The stand-in `gh` is on the service's PATH and records every call, so "nothing reaches a
 * tracker" is read from its log and its stored state; no real GitHub or GitLab is involved.
 *
 * The approval gate sits before the reader (`call_orbyn_tool` asks for an effect tool first), so a supervised thread holds
 * create, comment, set_state, link and unlink for an approval and the refusal comes only once it is allowed; a thread that may act is
 * refused at once. The list and read tools are never held.
 */

test.setTimeout(90_000);

const REFUSAL = "This project has no connected issue tracker.";

const READS: { tool: string; args: Record<string, unknown> }[] = [
  { tool: "orbyn_issue_list", args: { state: "open" } },
  { tool: "orbyn_issue_read", args: { key: "7" } },
];
const EFFECTS: { tool: string; args: Record<string, unknown> }[] = [
  {
    tool: "orbyn_issue_create",
    args: { title: "Disconnected create", body: "must not be written" },
  },
  {
    tool: "orbyn_issue_comment",
    args: { key: "12", body: "must not be written" },
  },
  { tool: "orbyn_issue_set_state", args: { key: "12", state: "Closed" } },
  { tool: "orbyn_issue_link", args: { key: "7" } },
  { tool: "orbyn_issue_unlink", args: { key: "7" } },
];

interface ForgeState {
  issues: { number: number; state: string; comments?: unknown[] }[];
  creates?: unknown[];
}
let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({
    fakeEngines: true,
    forge: true,
    issues: true,
  }));
});
test.afterAll(() => service?.stop());

const forge = () =>
  readForgeState(
    join(dirname(service.dataDir), "gh-state.json"),
  ) as unknown as ForgeState;
const writes = () => forgeWrites(service);
const pending = () =>
  service.api<{ id: string; thread_id: string }[]>(
    "GET",
    "/api/approvals?state=pending",
  );
const newThread = (title: string, permission: "supervised" | "full_access" = "supervised") =>
  createIssueToolThread(service, projectId, title, permission);
const run = (threadId: string, tool: string, args: Record<string, unknown>) =>
  runIssueTool(service, threadId, tool, args);
const runDecided = (threadId: string, tool: string, args: Record<string, unknown>, allow: boolean) =>
  runDecidedIssueTool(service, threadId, tool, args, allow);

function nothingReachedATracker(base: {
  calls: number;
  writes: number;
  creates: number;
}) {
  // Only CLI and viewer probes can run. No tracker call, creation or change to #12.
  expect(repositoryCallsSince(service, base.calls)).toEqual([]);
  expect(writes()).toHaveLength(base.writes);
  expect(forge().creates?.length ?? 0).toBe(base.creates);
  expect(forge().issues.find((issue) => issue.number === 12)).toMatchObject({
    state: "OPEN",
  });
}
const baseline = () => ({
  calls: service.ghCalls().length,
  writes: writes().length,
  creates: forge().creates?.length ?? 0,
});

test("the list and read tools answer the no-tracker refusal with no approval and no repository call, and the thread list stays empty", async () => {
  const thread = await newThread("Disconnected reads");
  const base = baseline();
  for (const { tool, args } of READS) {
    expect(await run(thread, tool, args), tool).toBe(
      `tool error=true ${REFUSAL}`,
    );
  }
  // The thread's own links need no tracker: an empty list, not a refusal.
  expect(await run(thread, "orbyn_issue_thread_list", {})).toBe(
    `tool error=false ${JSON.stringify({ issues: [] })}`,
  );
  expect(await pending()).toHaveLength(0);
  nothingReachedATracker(base);
});

test("in a thread that may act, the effect and link tools are refused at once with no approval held", async () => {
  const thread = await newThread("Disconnected effects", "full_access");
  const base = baseline();
  for (const { tool, args } of EFFECTS) {
    expect(await run(thread, tool, args), tool).toBe(
      `tool error=true ${REFUSAL}`,
    );
  }
  expect(await pending()).toHaveLength(0);
  nothingReachedATracker(base);
});

test("in a supervised thread the effect tools are held first, and an allowed or denied call still reaches no tracker", async () => {
  const thread = await newThread("Disconnected supervised effects");
  const base = baseline();
  // Recorded behaviour: the gate asks before the reader is looked up, so each call waits for one approval. Allowing it
  // runs the tool, which is refused with the same text; denying it is the gate's denial. Neither sends anything.
  for (const { tool, args } of EFFECTS) {
    const allowed = await runDecided(thread, tool, args, true);
    expect(allowed, tool).toBe(`tool error=true ${REFUSAL}`);
    expect(await pending()).toHaveLength(0);
  }
  const denied = await runDecided(
    thread,
    "orbyn_issue_create",
    EFFECTS[0]!.args,
    false,
  );
  expect(denied).toContain("tool error=true");
  expect(denied).not.toContain(REFUSAL);
  nothingReachedATracker(base);
  // The decisions were per call: the thread stayed supervised.
  expect(
    (
      await service.api<{ permission_mode: string }>(
        "GET",
        `/api/threads/${thread}`,
      )
    ).permission_mode,
  ).not.toBe("full_access");
});
