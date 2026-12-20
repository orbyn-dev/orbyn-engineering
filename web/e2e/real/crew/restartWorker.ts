import { expect } from "@playwright/test";
import type { CrewTaskLedger } from "../../../src/generated/CrewTaskLedger";
import type { FlowTaskDetail } from "../../../src/generated/FlowTaskDetail";
import type { NeedsYouList } from "../../../src/generated/NeedsYouList";
import type { QuestionRequest } from "../../../src/generated/QuestionRequest";
import type { ThreadFamily } from "../../../src/generated/ThreadFamily";

interface Daemon {
  api<T>(method: string, path: string, body?: unknown): Promise<T>;
}

export async function startWorker(daemon: Daemon, project: string, outcome: string) {
  const workspace = await daemon.api<{
    library?: { snapshot?: boolean };
  }>("GET", "/api/workspace");
  if (workspace.library?.snapshot) {
    await daemon.api("POST", "/api/workspace/setup", {});
  }
  const added = await daemon.api<{ id: string }>(
    "POST",
    "/api/projects/add",
    { path: project },
  );
  await daemon.api("POST", `/api/projects/${added.id}/trust`);
  await daemon.api("PUT", "/api/crew/autopilot/mode", {
    scope: "default",
    mode: "off",
  });

  // Start a real worker task via the lead thread (Codex) calling crew_start.
  const lead = await daemon.api<{ id: string }>("POST", "/api/threads", {
    project_id: added.id,
    engine: "codex",
    title: "Crew lead",
  });
  const call = {
    brief: {
      kind: "implement",
      outcome: outcome,
      inputs: [],
      files: [{ path: "restart.txt", mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The file is committed."],
      budget: { turns: 10, minutes: 30 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      checks: [
        {
          id: "chk-ok",
          kind: "command",
          params: { run: "true" },
          proves: "The command exits 0.",
        },
      ],
      protected_paths: [],
    },
  };
  await daemon.api("POST", `/api/threads/${lead.id}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await expect
    .poll(
      async () =>
        (
          await daemon.api<{ last_run_state: string | null }>(
            "GET",
            `/api/threads/${lead.id}`,
          )
        ).last_run_state,
      { timeout: 30_000 },
    )
    .toBe("completed");

  const board = await daemon.api<{
    columns: { cards: { id: string; name: string }[] }[];
  }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(lead.id)}`);
  const card = board.columns
    .flatMap((column) => column.cards)
    .find((one) => one.name === outcome);
  expect(card, "task started by crew_start is on the board").toBeTruthy();
  const taskId = card!.id;

  // Wait until the worker is live and running.
  await expect
    .poll(
      async () =>
        (
          await daemon.api<FlowTaskDetail>(
            "GET",
            `/api/crew/flow/tasks/${encodeURIComponent(taskId)}`,
          )
        ).row.state,
      { timeout: 30_000 },
    )
    .toBe("running");

  return { added, taskId, leadId: lead.id };
}

const pending = (daemon: Daemon, id: string) =>
  daemon.api<QuestionRequest[]>("GET", `/api/questions?thread_id=${encodeURIComponent(id)}&state=pending`);

// Every new worker turn records its initiating message, even if it finishes before our first read.
async function inputIds(daemon: Daemon, workerId: string) {
  const messages = await daemon.api<{ role: string; message_id: string }[]>("GET", `/api/threads/${workerId}/messages`);
  return messages.filter((message) => message.role === "user").map((message) => message.message_id);
}

export async function cancelQuestion(daemon: Daemon, project: string, outcome: string) {
  const question = "Which target should I use?";
  const { leadId, taskId } = await startWorker(daemon, project, `[crew-ask:${question}] ${outcome}`);
  const needs = () => daemon.api<NeedsYouList>("GET", "/api/crew/needs-you");
  await expect.poll(async () => (await needs()).items, { timeout: 90_000 }).toMatchObject([
    { kind: "task_needs_person", id: taskId, question },
  ]);
  const workerId = (await needs()).items[0]?.thread_id;
  if (!workerId || workerId === leadId) throw new Error("Expected the worker's own question");
  const questions = await pending(daemon, workerId);
  expect(questions).toHaveLength(1);
  const family = await daemon.api<ThreadFamily>("GET", `/api/threads/${leadId}/family`);
  expect(family.threads).toMatchObject([
    { id: leadId },
    { id: workerId, active_run: { id: questions[0]!.run_id }, lifecycle: { parent_thread_id: leadId, relation: "subagent" } },
  ]);
  const inputs = await inputIds(daemon, workerId);
  expect(inputs.length).toBeGreaterThan(0);
  const receipt = await daemon.api("POST", `/api/crew/tasks/${taskId}/cancel`, { reason: "No longer needed" });
  expect(receipt).toEqual({ task: taskId, state: "cancelled", already: false });
  return { leadId, taskId, workerId, inputs };
}

export async function expectCancelled(daemon: Daemon, cancelled: Awaited<ReturnType<typeof cancelQuestion>>) {
  const { leadId, taskId, workerId, inputs } = cancelled;
  expect(await inputIds(daemon, workerId)).toEqual(inputs);
  const task = await daemon.api<FlowTaskDetail>("GET", `/api/crew/flow/tasks/${taskId}`);
  expect(task).toMatchObject({ crew: leadId, row: { id: taskId, state: "cancelled", resumed: false } });
  const ledger = await daemon.api<CrewTaskLedger>("GET", `/api/crew/tasks/${taskId}/ledger`);
  expect(ledger).toMatchObject({ task_id: taskId, lines: [{ kind: "cancelled" }], total: 1 });
  expect(await pending(daemon, workerId)).toEqual([]);
  expect(await pending(daemon, leadId)).toEqual([]);
  expect((await daemon.api<NeedsYouList>("GET", "/api/crew/needs-you")).items).toEqual([]);
  const family = await daemon.api<ThreadFamily>("GET", `/api/threads/${leadId}/family`);
  expect(family.threads).toMatchObject([
    { id: leadId },
    { id: workerId, active_run: null, lifecycle: { parent_thread_id: leadId, relation: "subagent" } },
  ]);
}
