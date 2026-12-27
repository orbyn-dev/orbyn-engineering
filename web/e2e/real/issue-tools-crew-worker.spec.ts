import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { Thread } from "../../src/generated/Thread";
import { readForgeState } from "./forge-state";
import { settled, startProject, type Service } from "./service";

/**
 * N24, the Crew worker half: a worker's call to each issue effect tool is refused, not held for an approval, and nothing
 * reaches the tracker. The fake Claude worker (the engine a worker may use here) makes the calls a
 * `[crew-worker-call:tool]{args}[/crew-worker-call]` directive in its brief names, over the worker's own MCP, and answers
 * with each reply. The tracker is the stand-in `gh` of the other issue tool runs.
 */

test.skip(
  process.platform !== "darwin" && process.platform !== "linux",
  "A Crew worker needs macOS sandbox-exec or Linux Landlock/bwrap; other platforms refuse one before it starts.",
);
test.setTimeout(90_000);

const CALLS: { tool: string; args: Record<string, unknown> }[] = [
  {
    tool: "orbyn_issue_create",
    args: { title: "From a crew worker", body: "must not be written" },
  },
  {
    tool: "orbyn_issue_comment",
    args: { key: "12", body: "must not be written" },
  },
  { tool: "orbyn_issue_set_state", args: { key: "12", state: "Closed" } },
];

let service: Service;
let projectId = "";

const TMPDIR = process.env.TMPDIR;

test.beforeAll(async () => {
  // A worker's restriction refuses a path that goes through a link, and macOS's temp folder is one (/var is /private/var).
  process.env.TMPDIR = realpathSync(tmpdir());
  ({ service, projectId } = await startProject({
    fakeEngines: true,
    forge: true,
    issues: true,
    crewPreview: true,
  }));
  // The worker's restriction resolves the engine's config folder (`CLAUDE_CONFIG_DIR`), which a fresh profile lacks.
  mkdirSync(join(dirname(service.dataDir), "claude"), { recursive: true });
  // The issue reader names a tracker from the origin remote; point it at the URL the stand-in `gh` answers for.
  execFileSync(
    "git",
    ["remote", "set-url", "origin", "https://github.com/o/r.git"],
    { cwd: service.repo },
  );
  await service.api("POST", "/api/issues/trackers/github/connect", {
    scope: "o/r",
  });
});
test.afterAll(async () => {
  await service?.stop();
  if (TMPDIR === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = TMPDIR;
});

interface ForgeState {
  issues: { number: number; state: string; comments?: unknown[] }[];
  creates?: unknown[];
}
const forge = () =>
  readForgeState<ForgeState>(join(dirname(service.dataDir), "gh-state.json"));
const writes = () =>
  service
    .ghCalls()
    .filter((call) => call.includes("POST") || call.includes("PATCH"));

test("a Crew worker's create, comment and set_state calls are refused and nothing reaches the tracker", async () => {
  const before = {
    writes: writes().length,
    creates: forge().creates?.length ?? 0,
  };
  const lead = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Crew lead",
  });
  const outcome = `Call the issue tools. ${CALLS.map((call) => `[crew-worker-call:${call.tool}]${JSON.stringify(call.args)}[/crew-worker-call]`).join(" ")}`;
  const start = {
    brief: {
      kind: "implement",
      outcome,
      inputs: [],
      files: [{ path: "note.txt", mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The calls are answered."],
      budget: { turns: 1, minutes: 10 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      checks: [
        {
          id: "chk-ok",
          kind: "command",
          params: { run: "exit 0" },
          proves: "The command exits 0.",
        },
      ],
      protected_paths: [],
    },
  };
  await service.api("POST", `/api/threads/${lead.id}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(start)}[/mcp-call]`,
  });
  await settled(service, lead.id);
  const started = (
    await service.api<{ role: string; text: string }[]>(
      "GET",
      `/api/threads/${lead.id}/messages`,
    )
  ).find((message) => message.text.startsWith("tool error=false "));
  const worker = (
    JSON.parse(started!.text.slice("tool error=false ".length)) as {
      worker: { thread: string };
    }
  ).worker.thread;

  // The worker's one turn answers with each call's reply, in order.
  let answer = "";
  await expect
    .poll(
      async () => {
        // This new worker has a one-turn budget. A failed or cancelled run
        // cannot produce the replies, but a completed turn may still be settling.
        const { active_run, last_run_state } = await service.api<Thread>(
          "GET",
          `/api/threads/${worker}`,
        );
        if (!active_run && (last_run_state === "failed" || last_run_state === "cancelled")) {
          throw new Error(`Issue tool worker ended without replies: ${last_run_state}`);
        }
        const messages = await service.api<{ role: string; text: string }[]>(
          "GET",
          `/api/threads/${worker}/messages`,
        );
        answer = messages
          .filter((message) => message.role === "assistant")
          .map((message) => message.text)
          .join("\n");
        return answer;
      },
      { timeout: 60_000 },
    )
    .toContain("orbyn_issue_set_state");

  // Each tool answered at once with the documented refusal: an error, not a held approval and not an issue.
  expect(answer.split("\n")).toEqual(
    CALLS.map(
      (call) =>
        `${call.tool} error=true: A crew worker cannot use ${call.tool}.`,
    ),
  );
  expect(
    (
      await service.api<{ id: string; state: string }[]>(
        "GET",
        "/api/approvals?state=pending",
      )
    ).length,
  ).toBe(0);

  // Nothing reached the tracker: no POST or PATCH from `gh`, no issue created, #12 still open with its comments.
  expect(writes()).toHaveLength(before.writes);
  expect(forge().creates?.length ?? 0).toBe(before.creates);
  expect(forge().issues.find((issue) => issue.number === 12)).toMatchObject({
    state: "OPEN",
  });
  expect(
    forge().issues.find((issue) => issue.number === 12)?.comments ?? [],
  ).toHaveLength(0);
});
