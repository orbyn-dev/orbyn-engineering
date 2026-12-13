import { describe, expect, it } from "vitest";
import type { Thread } from "../../../api/types";
import type { BotSessionState } from "../../../generated/BotSessionState";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import {
  actionLabelForRole,
  bestBotState,
  buildTeamPresence,
  mapWireBotRole,
  presenceTaskLine,
  recentTeamResults,
  teamReactions,
} from "./useCrewTeamPresence";

function thread(id: string, title: string, updatedAt = "2026-12-11T00:00:00Z"): Thread {
  return {
    id,
    project_id: "p-app",
    title,
    engine: "claude",
    model: null,
    cwd: "/fixture/p-app",
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    created_at: "2026-12-10T00:00:00Z",
    updated_at: updatedAt,
    lifecycle: {
      pinned_at: null,
      archived_at: null,
      settled_at: null,
      snoozed_until: null,
      unread: false,
      auto_settle: null,
      position: 0,
      parent_thread_id: null,
      relation: null,
      permission_mode: "supervised",
    },
    scratch: false,
  } as Thread;
}

function bot(
  threadId: string,
  botId: string,
  role: CrewBotRole,
  state: BotSessionState,
  overrides: Partial<DelegatedBotSummary> = {},
): DelegatedBotSummary {
  return {
    thread_id: threadId,
    bot_id: botId,
    bot_name: botId,
    role,
    face_shape: "hex",
    face_color: "blue",
    state,
    status_label: "",
    queue_depth: 0,
    ...overrides,
  };
}

describe("buildTeamPresence", () => {
  it("groups live threads by canonical role and keeps the most urgent state", () => {
    const first = thread("t-one", "Build OAuth callback");
    const second = thread("t-two", "Redirect allow-list");
    const presence = buildTeamPresence(
      [first, second],
      {
        "t-one": [
          bot("t-one", "build", "builder", "executing", { status_label: "Building app" }),
          bot("t-one", "review", "reviewer", "paused"),
        ],
        "t-two": [
          bot("t-two", "build", "builder", "acquiring"),
          bot("t-two", "build-old", "builder", "retired"),
        ],
      },
    );

    expect(presence.builder?.sessions.map((session) => session.threadId)).toEqual(["t-one", "t-two"]);
    expect(presence.builder?.state).toBe("working");
    expect(presence.builder?.label).toBe("Building app");
    expect(presence.reviewer?.state).toBe("waiting");
    expect(presence.reviewer?.sessions[0]?.label).toBe("Waiting on you");
    expect(presence.researcher).toBeUndefined();
  });

  it("maps the chief, QA tester, designer and failed labels into role cards", () => {
    const first = thread("t-one", "Awaiting approval");
    const second = thread("t-two", "Broken build");
    const presence = buildTeamPresence(
      [first, second],
      {
        "t-one": [bot("t-one", "chief", "architect", "paused")],
        "t-two": [
          bot("t-two", "qa", "tester", "dormant", { last_error: "tests failed" }),
          bot("t-two", "design", "designer", "compacting", { status_label: "Compacting context" }),
        ],
      },
    );

    expect(presence.chief_of_staff?.state).toBe("waiting");
    expect(presence.chief_of_staff?.label).toBe("Waiting on you");
    expect(presence.qa?.state).toBe("failed");
    expect(presence.qa?.sessions[0]?.label).toBe("Failed");
    expect(presence.designer?.state).toBe("compacting");
    expect(presence.designer?.label).toBe("Compacting");
  });

  it("keeps the queued pill word and drops dormant bots that did not fail", () => {
    const presence = buildTeamPresence(
      [thread("t-one", "Waiting thread"), thread("t-two", "Old thread")],
      {
        "t-one": [bot("t-one", "review", "reviewer", "queued", { status_label: "Queued" })],
        "t-two": [
          bot("t-two", "build", "builder", "dormant"),
          bot("t-two", "review-old", "reviewer", "dormant"),
          bot("t-two", "qa-old", "tester", "dormant", { last_error: "tests failed" }),
        ],
      },
    );

    expect(presence.reviewer?.state).toBe("idle");
    expect(presence.reviewer?.label).toBe("Queued");
    expect(presence.reviewer?.sessions).toHaveLength(1);
    expect(presence.builder).toBeUndefined();
    expect(presence.qa?.state).toBe("failed");
    expect(presence.qa?.sessions.map((session) => session.threadId)).toEqual(["t-two"]);
  });

  it("uses the thread title and a count suffix for the card's task line", () => {
    const sessions = [
      {
        threadId: "t-one",
        threadTitle: "Build OAuth callback",
        botId: "build",
        botName: "Builder",
        role: "builder" as const,
        state: "working" as const,
        label: "Building app",
        updatedAt: "2026-12-11T00:00:00Z",
      },
      {
        threadId: "t-two",
        threadTitle: "Redirect allow-list",
        botId: "build",
        botName: "Builder",
        role: "builder" as const,
        state: "thinking" as const,
        label: "Thinking",
        updatedAt: "2026-12-11T00:00:00Z",
      },
    ];
    expect(presenceTaskLine(sessions, "Build features")).toBe(
      "Building app · Build OAuth callback +1 more",
    );
    expect(presenceTaskLine([], "Build features")).toBe("Build features");
  });
});

describe("presence helpers", () => {
  it("ranks waiting and failed above active work, and falls back to idle", () => {
    expect(bestBotState([])).toBe("idle");
    expect(bestBotState(["idle", "thinking", "working"])).toBe("working");
    expect(bestBotState(["working", "failed"])).toBe("failed");
    expect(bestBotState(["failed", "waiting"])).toBe("waiting");
  });

  it("maps wire roles and action labels", () => {
    expect(mapWireBotRole("architect")).toBe("chief_of_staff");
    expect(mapWireBotRole("tester")).toBe("qa");
    expect(mapWireBotRole("reviewer")).toBe("reviewer");
    expect(mapWireBotRole("builder")).toBe("builder");
    expect(mapWireBotRole("custom")).toBe("custom");
    expect(actionLabelForRole("builder", "working")).toBe("Building app");
    expect(actionLabelForRole("qa", "working")).toBe("Testing flow");
    expect(actionLabelForRole("researcher", "working")).toBe("Reading code");
    expect(actionLabelForRole("designer", "thinking")).toBe("Designing UI");
    expect(actionLabelForRole("reviewer", "idle")).toBe("Idle");
    expect(actionLabelForRole("chief_of_staff", "waiting")).toBe("Waiting on you");
  });
});

describe("Team overview evidence", () => {
  const running = bot("one", "build", "builder", "executing", { active_task_id: "task-1" });
  const waiting = { ...running, state: "paused" as const };
  const done = bot("one", "build", "builder", "dormant", { status_label: "Done" });

  it("compares connected samples of the same worker without replaying settled history", () => {
    expect(teamReactions({}, { one: [done] })).toEqual({});
    expect(teamReactions({ one: [done] }, { one: [done] })).toEqual({});
    expect(teamReactions({ one: [running] }, { one: [waiting] }).builder?.kind).toBe("look-up");
    expect(teamReactions({ one: [waiting] }, { one: [running] }).builder?.kind).toBe("focus");
    expect(teamReactions({ one: [running] }, { one: [done] }).builder?.kind).toBe("success");
    for (const other of [{ status_label: "Stopped" }, { status_label: "" }, { last_error: "Failed" }, { worker_thread_id: "another" }]) {
      expect(teamReactions({ one: [running] }, { one: [{ ...done, ...other }] })).toEqual({});
    }
  });

  it("requires a terminal label and separates completion, failure and stopping from verification", () => {
    const results = recentTeamResults([thread("one", "Restore project preferences")], { one: [
      done,
      bot("one", "review", "reviewer", "dormant", { status_label: "Failed", last_error: "A check failed." }),
      bot("one", "qa", "tester", "retired", { status_label: "Stopped" }),
      bot("one", "quiet", "tester", "dormant"),
      bot("one", "other", "tester", "executing", { status_label: "Done" }),
    ] });
    expect(results.map((result) => result.label)).toEqual(["Done", "Failed", "Stopped"]);
    expect(results[1]?.reason).toBe("A check failed.");
  });
});
