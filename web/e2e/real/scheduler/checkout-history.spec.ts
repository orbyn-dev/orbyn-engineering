import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import type { TaskRun } from "../../../src/generated/TaskRun";
import type { Thread } from "../../../src/generated/Thread";
import { startProject } from "../service";

test("concurrent scheduled turns each record their own managed checkout once", async ({ request }) => {
  test.setTimeout(90_000);
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    const schedule = async (name: string) => {
      const thread = await service.api<Thread>("POST", "/api/threads", {
        project_id: projectId, engine: "codex", title: name, worktree: name,
      });
      const branch = execFileSync("git", ["branch", "--show-current"], {
        cwd: thread.cwd, encoding: "utf8",
      }).trim();
      expect(branch).not.toBe("");
      expect(thread.worktree).toMatchObject({ path: thread.cwd, branch });
      const task = await service.api<{ id: string }>("POST", "/api/tasks", {
        project_id: projectId, thread_id: thread.id, engine: "codex", name,
        prompt: `Check ${name} [hang]`,
        schedule: { kind: "interval", every_minutes: 60 },
      });
      return { thread, branch, taskId: task.id };
    };

    const first = await schedule("morning");
    const second = await schedule("evening");
    expect(first.thread.cwd).not.toBe(second.thread.cwd);
    expect(first.branch).not.toBe(second.branch);
    const targets = [first, second];
    const accepted = await Promise.all(targets.map(({ taskId }) =>
      service.api<{ thread_id: string }>("POST", `/api/tasks/${taskId}/run`)));
    expect(accepted.map((row) => row.thread_id)).toEqual(targets.map(({ thread }) => thread.id));

    // Both scripted engines hold their turns until steered. A serialized second
    // admission would never reach this barrier.
    await expect.poll(async () => Promise.all(targets.map(async ({ thread }) => {
      const current = await service.api<Thread>("GET", `/api/threads/${thread.id}`);
      return current.active_run?.state;
    })), { timeout: 25_000 }).toEqual(["running", "running"]);
    const released = await Promise.all(targets.map(({ thread }) =>
      service.api<{ state: string }>("POST", `/api/threads/${thread.id}/steer`, { prompt: "finish" })));
    expect(released.map((row) => row.state)).toEqual(["delivered", "delivered"]);

    await expect.poll(async () => Promise.all(targets.map(async ({ taskId }) => {
      const rows = await service.api<TaskRun[]>("GET", `/api/tasks/${taskId}/runs`);
      return rows.map((row) => row.outcome);
    })), { timeout: 60_000 }).toEqual([["completed"], ["completed"]]);

    // Only now connect the independent Playwright HTTP client to the local daemon.
    const token = new URL(service.page).searchParams.get("token");
    const headers = { Authorization: `Bearer ${token}` };
    for (const { taskId, thread, branch } of targets) {
      const history = await request.get(`${service.url}/api/tasks/${taskId}/runs`, { headers });
      expect(history.status()).toBe(200);
      expect(await history.json()).toMatchObject([{
        task_id: taskId, thread_id: thread.id, source: "manual", outcome: "completed",
        destination: { project_id: projectId, cwd: thread.cwd, branch },
      }]);
      const audit = await request.get(`${service.url}/api/audit?thread_id=${thread.id}&limit=200`, { headers });
      expect(audit.status()).toBe(200);
      const entries = await audit.json() as { action: string }[];
      expect(entries.filter((entry) => entry.action === "run.admit")).toHaveLength(1);
    }
  } finally {
    await service.stop();
  }
});
