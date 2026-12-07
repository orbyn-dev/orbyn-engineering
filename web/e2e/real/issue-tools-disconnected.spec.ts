import { expect, test } from "@playwright/test";
import { dirname, join } from "node:path";
import { readForgeState } from "./forge-state";
import { settled, startProject, type Service } from "./service";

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
interface Message {
  role: string;
  text: string;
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
const writes = () =>
  service
    .ghCalls()
    .filter((call) => call.includes("POST") || call.includes("PATCH"));
const pending = () =>
  service.api<{ id: string; thread_id: string }[]>(
    "GET",
    "/api/approvals?state=pending",
  );
const prompt = (tool: string, args: Record<string, unknown>) =>
  `[mcp-call:${tool}]${JSON.stringify(args)}[/mcp-call]`;

async function newThread(title: string, permission: "supervised" | "full_access" = "supervised") {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title,
  });
  await service.api("PATCH", `/api/threads/${thread.id}`, {
    permission_mode: permission,
  });
  return thread.id;
}

/** What the run's tool call answered: the assistant text the fake engine was given, after the messages already there. */
async function answer(threadId: string, before: number): Promise<string> {
  const messages = await service.api<Message[]>(
    "GET",
    `/api/threads/${threadId}/messages`,
  );
  return messages
    .slice(before)
    .filter((message) => message.role === "assistant")
    .map((message) => message.text)
    .join("\n");
}
const count = async (threadId: string) =>
  (await service.api<Message[]>("GET", `/api/threads/${threadId}/messages`))
    .length;

/** One run for one tool call that is never held. */
async function run(
  threadId: string,
  tool: string,
  args: Record<string, unknown>,
): Promise<string> {
  const before = await count(threadId);
  await service.api("POST", `/api/threads/${threadId}/runs`, {
    prompt: prompt(tool, args),
  });
  await settled(service, threadId);
  return answer(threadId, before);
}

/** One run of a supervised thread's effect tool: held for an approval, nothing sent, then decided through the route. */
async function runDecided(
  threadId: string,
  tool: string,
  args: Record<string, unknown>,
  allow: boolean,
): Promise<string> {
  const before = await count(threadId);
  const calls = service.ghCalls().length;
  await service.api("POST", `/api/threads/${threadId}/runs`, {
    prompt: prompt(tool, args),
  });
  let approvalId = "";
  await expect
    .poll(
      async () => {
        approvalId =
          (await pending()).find((approval) => approval.thread_id === threadId)
            ?.id ?? "";
        return approvalId;
      },
      { timeout: 30_000 },
    )
    .not.toBe("");
  expect(service.ghCalls().slice(calls)).toHaveLength(0);
  await service.api("POST", `/api/approvals/${approvalId}/decide`, {
    allow,
    remember: false,
  });
  await settled(service, threadId);
  return answer(threadId, before);
}

function nothingReachedATracker(base: {
  calls: number;
  writes: number;
  creates: number;
}) {
  // No `gh` process at all, so no POST or PATCH, no issue created, and #12 still open with its stored comments.
  expect(service.ghCalls()).toHaveLength(base.calls);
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

test("the list and read tools answer the no-tracker refusal with no approval and no gh call, and the thread list stays empty", async () => {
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
