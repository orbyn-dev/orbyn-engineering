import { beforeEach, describe, expect, it } from "vitest";
import type { DirectBotMessageResponse } from "../../src/generated/DirectBotMessageResponse.ts";
import type { DirectBotMessagesResponse } from "../../src/generated/DirectBotMessagesResponse.ts";
import { createCrewChannelMock } from "../crewChannel.ts";

let mock: ReturnType<typeof createCrewChannelMock>;

beforeEach(() => {
  mock = createCrewChannelMock();
  mock.reset(true);
});

function call(method: string, path: string, body?: unknown) {
  const result = mock.handle(method, path, body);
  expect(result, `${method} ${path}`).not.toBeNull();
  return result!;
}

const messagesPath = (thread = "t-done", bot = "build") =>
  `/api/crew/threads/${thread}/bots/${bot}/messages`;

const sendBody = (overrides: Record<string, unknown> = {}) => ({
  project_id: "p-app",
  client_message_id: "client-1",
  text: "Original queued prompt",
  action: "queue",
  ...overrides,
});

function sent(response: ReturnType<typeof call>): DirectBotMessageResponse {
  return response.body as DirectBotMessageResponse;
}

function listed(response: ReturnType<typeof call>): DirectBotMessagesResponse {
  return response.body as DirectBotMessagesResponse;
}

function botIn(response: ReturnType<typeof call>, botId: string) {
  return sent(response).delegated_bots.find((bot) => bot.bot_id === botId);
}

describe("mock direct bot messages", () => {
  it("sends queued messages, lists them oldest first and replays one durable client id", () => {
    const first = call("POST", messagesPath(), sendBody());
    expect(first.status).toBe(200);
    const body = sent(first);
    expect(body.replayed).toBe(false);
    expect(body.message.status).toBe("queued");
    expect(body.message.queued_text).toBe("Original queued prompt");
    expect(body.message.task_id).toBeTruthy();
    expect(body.message.bot_id).toBe("build");
    expect(botIn(first, "build")?.queue_depth).toBe(2);
    const id = body.message.id;

    const replay = call("POST", messagesPath(), sendBody());
    expect(sent(replay).replayed).toBe(true);
    expect(sent(replay).message.id).toBe(id);
    expect(botIn(replay, "build")?.queue_depth).toBe(2);

    const second = call("POST", messagesPath("t-done", "research"), sendBody({ client_message_id: "client-2", text: "Ask research" }));
    expect(second.status).toBe(200);
    expect(sent(second).message.status).toBe("queued");
    expect(botIn(second, "research")?.queue_depth).toBe(1);
    expect(botIn(second, "research")?.state).toBe("queued");

    const list = call("GET", messagesPath());
    expect(list.status).toBe(200);
    expect(listed(list).thread_id).toBe("t-done");
    expect(listed(list).messages).toHaveLength(1);
    expect(listed(list).messages[0]).toMatchObject({
      id,
      client_message_id: "client-1",
      status: "queued",
      queued_text: "Original queued prompt",
    });
    expect(listed(call("GET", messagesPath("t-done", "research"))).messages).toHaveLength(1);

    // The thread's project is fixed by its first direct message; another project is refused.
    const mismatch = call("POST", messagesPath(), sendBody({ client_message_id: "client-3", project_id: "p-other" }));
    expect((mismatch.body as { code: string }).code).toBe("invalid_input");
    expect(listed(call("GET", messagesPath())).messages).toHaveLength(1);
  });

  it("edits a queued prompt and removes it idempotently, refusing further edits", () => {
    call("POST", "/api/crew/threads/t-done/stop-all");
    const queued = call("POST", messagesPath(), sendBody());
    expect(sent(queued).message.status).toBe("queued");
    expect(botIn(queued, "build")?.queue_depth).toBe(1);
    const id = sent(queued).message.id;
    const taskId = sent(queued).message.task_id;

    const edited = call("PATCH", `${messagesPath()}/${id}`, { text: "Edited queued prompt" });
    expect(edited.status).toBe(200);
    expect(sent(edited).message).toMatchObject({
      id,
      status: "queued",
      queued_text: "Edited queued prompt",
      task_id: taskId,
    });
    expect(sent(edited).replayed).toBe(false);
    expect(listed(call("GET", messagesPath())).messages[0]?.queued_text).toBe("Edited queued prompt");

    const extraField = call("PATCH", `${messagesPath()}/${id}`, { text: "x", status: "delivered" });
    expect(extraField.status).toBe(400);
    expect((extraField.body as { code: string }).code).toBe("invalid_input");
    const blank = call("PATCH", `${messagesPath()}/${id}`, { text: "   " });
    expect(blank.status).toBe(400);
    expect((blank.body as { code: string }).code).toBe("invalid_input");
    expect(listed(call("GET", messagesPath())).messages[0]?.queued_text).toBe("Edited queued prompt");

    for (const [path, expected] of [
      [`${messagesPath()}/direct-missing`, 404],
      [`${messagesPath("t-done", "review")}/${id}`, 404],
      [`${messagesPath("t-other", "build")}/${id}`, 404],
    ] as const) {
      const refused = call("PATCH", path, { text: "wrong target" });
      expect(refused.status).toBe(expected);
      expect((refused.body as { code: string }).code).toBe("not_found");
    }

    const removed = call("DELETE", `${messagesPath()}/${id}`);
    expect(removed.status).toBe(200);
    expect(sent(removed).message).toMatchObject({
      id,
      status: "declined",
      reason: "Removed before it started.",
      task_id: taskId,
    });
    expect(sent(removed).message.queued_text).toBeUndefined();
    expect(sent(removed).replayed).toBe(false);
    expect(botIn(removed, "build")).toMatchObject({ state: "dormant", status_label: "Idle", queue_depth: 0 });
    expect((call("GET", "/api/crew/threads/t-done/bots").body as { state: string }).state).toBe("idle");

    // A repeated removal returns the same declined row without touching the queue again.
    const again = call("DELETE", `${messagesPath()}/${id}`);
    expect(again.status).toBe(200);
    expect(sent(again).message.status).toBe("declined");
    expect(botIn(again, "build")?.queue_depth).toBe(0);

    const lateEdit = call("PATCH", `${messagesPath()}/${id}`, { text: "revive" });
    expect(lateEdit.status).toBe(409);
    expect((lateEdit.body as { code: string }).code).toBe("task_busy");
    expect((lateEdit.body as { message: string }).message).toContain("already declined");
    expect(listed(call("GET", messagesPath())).messages[0]?.status).toBe("declined");

    // Replaying the client id after removal returns the declined record, not a new send.
    const replay = call("POST", messagesPath(), sendBody());
    expect(sent(replay).replayed).toBe(true);
    expect(sent(replay).message.id).toBe(id);
    expect(sent(replay).message.status).toBe("declined");
    expect(listed(call("GET", messagesPath())).messages).toHaveLength(1);
  });

  it("delivers a steer to an active bot and refuses edits/removals of that started record", () => {
    const steer = call("POST", messagesPath(), sendBody({ client_message_id: "client-steer", text: "Steer now", action: "steer" }));
    expect(steer.status).toBe(200);
    expect(sent(steer).message).toMatchObject({
      status: "delivered",
      task_id: "task-build-1",
      worker_thread_id: "worker-direct-build",
    });
    expect(sent(steer).message.queued_text).toBeUndefined();
    const id = sent(steer).message.id;

    const edit = call("PATCH", `${messagesPath()}/${id}`, { text: "too late" });
    expect(edit.status).toBe(409);
    expect((edit.body as { code: string }).code).toBe("task_busy");
    expect((edit.body as { message: string }).message).toContain("already delivered");
    const remove = call("DELETE", `${messagesPath()}/${id}`);
    expect(remove.status).toBe(409);
    expect((remove.body as { message: string }).message).toContain("already delivered");
    expect(listed(call("GET", messagesPath())).messages[0]?.status).toBe("delivered");
  });

  it("declines for an unready project, a disabled bot or a paused bot and keeps the record", () => {
    mock.reset(false);
    const unready = call("POST", messagesPath(), sendBody());
    expect(unready.status).toBe(200);
    expect(sent(unready).message.status).toBe("declined");
    expect(sent(unready).message.reason).toContain("Project Crew setup is not ready");
    expect(sent(unready).message.task_id).toBeUndefined();
    expect(sent(unready).message.queued_text).toBeUndefined();
    const replay = call("POST", messagesPath(), sendBody());
    expect(sent(replay).replayed).toBe(true);
    expect(sent(replay).message.status).toBe("declined");
    expect(listed(call("GET", messagesPath())).messages).toHaveLength(1);

    mock.reset(true);
    const profilePath = "/api/crew/projects/p-app/profile";
    const profile = call("GET", profilePath).body as { roster: Array<{ id: string; enabled: boolean }> } & Record<string, unknown>;
    for (const bot of profile.roster) if (bot.id === "build") bot.enabled = false;
    call("PUT", profilePath, profile);
    const disabled = call("POST", messagesPath(), sendBody({ client_message_id: "client-disabled" }));
    expect(sent(disabled).message.status).toBe("declined");
    expect(sent(disabled).message.reason).toContain("disabled in Project Crew setup");
    // The disabled bot was never added to a queue.
    expect(botIn(disabled, "build")?.queue_depth).toBe(1);

    mock.reset(true);
    call("POST", "/api/crew/threads/t-done/bots/build/stop");
    const paused = call("POST", messagesPath(), sendBody({ client_message_id: "client-paused" }));
    expect(sent(paused).message.status).toBe("declined");
    expect(sent(paused).message.reason).toContain("This bot is paused");
    const continued = call("POST", messagesPath(), sendBody({ client_message_id: "client-continue", action: "continue" }));
    expect(sent(continued).message.status).toBe("queued");
    expect(sent(continued).message.queued_text).toBe("Original queued prompt");
  });

  it("validates targets, prompts, client ids and edit bodies like the W5 routes", () => {
    for (const [body, status, code] of [
      [sendBody({ text: "   " }), 400, "invalid_input"],
      [sendBody({ client_message_id: "" }), 400, "invalid_input"],
      [sendBody({ client_message_id: "x".repeat(201) }), 400, "invalid_input"],
      [sendBody({ client_message_id: "bad\u0007id" }), 400, "invalid_input"],
      [sendBody({ reply_to_task_id: "task-1" }), 400, "invalid_input"],
      [sendBody({ permission_mode: "full_access" }), 400, "invalid_input"],
      [sendBody({ project_id: "" }), 400, "invalid_input"],
      [sendBody({ attachment_ids: ["unknown-attachment"] }), 400, "invalid_request"],
    ] as const) {
      const refused = call("POST", messagesPath(), body);
      expect(refused.status).toBe(status);
      expect((refused.body as { code: string }).code).toBe(code);
    }

    const ghost = call("POST", messagesPath("t-done", "ghost"), sendBody());
    expect(ghost.status).toBe(400);
    expect((ghost.body as { code: string }).code).toBe("invalid_input");
    const chief = call("POST", messagesPath("t-done", "chief"), sendBody());
    expect(chief.status).toBe(400);
    expect((chief.body as { message: string }).message).toContain("parent composer");
    // None of the refusals created a message row.
    expect(listed(call("GET", messagesPath())).messages).toHaveLength(0);

    // A steer with no active turn and a continue with no eligible session decline the record.
    call("POST", "/api/crew/threads/t-done/stop-all");
    const noSteer = call("POST", messagesPath(), sendBody({ client_message_id: "client-no-steer", action: "steer" }));
    expect(sent(noSteer).message.status).toBe("declined");
    expect(sent(noSteer).message.reason).toContain("no running turn to steer");
    const noContinue = call("POST", messagesPath(), sendBody({ client_message_id: "client-no-continue", action: "continue" }));
    expect(sent(noContinue).message.status).toBe("declined");
    expect(sent(noContinue).message.reason).toContain("no eligible session to continue");
  });
});
