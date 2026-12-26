import { describe, expect, it } from "vitest";
import type { AgUiEvent, JsonValue, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../projection";

const ev = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t",
  run_id: "r",
  ts: "2026-10-31T10:00:00Z",
  event,
});

describe("applyEvents sign-in and failed-engine attribution", () => {
  it.each(["deepseek", "deepseek:work"])("keeps %s external when sign-in uses connection settings", (engine) => {
    const payloads: JsonValue[] = [{ command: null, engine, bundled: false }, { command: null, engine }];
    for (const value of payloads) {
      const events: WireThreadEvent[] = [
        ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
        ev(2, { type: "CUSTOM", name: "engine.sign_in_required", value }),
        ev(3, { type: "RUN_ERROR", message: "401 Unauthorized", code: "engine_failed" }),
      ];
      const pending = applyEvents("t", emptyLog, events.slice(0, 2));
      for (const log of [applyEvents("t", emptyLog, events), applyEvents("t", pending, events.slice(2))]) {
        expect(log.items[0]).toMatchObject({
          kind: "notice",
          runEngine: engine,
          signIn: { command: null, engine, bundled: false },
        });
      }
    }
  });

  it("attaches engine.sign_in_required metadata and runEngine onto the failed run's NoticeItem across single and incremental batches", () => {
    const events: WireThreadEvent[] = [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      {
        ...ev(2, {
          type: "CUSTOM",
          name: "engine.sign_in_required",
          value: { command: null, engine: "deepseek", bundled: true },
        }),
        run_id: null,
      },
      ev(3, {
        type: "RUN_ERROR",
        message: "DeepSeek isn't connected. Open connection settings to sign in or check your API key, then try again.",
        code: "engine_failed",
      }),
    ];
    const single = applyEvents("t", emptyLog, events);
    expect(single.items[0]).toMatchObject({
      kind: "notice",
      tone: "error",
      runEngine: "deepseek",
      signIn: { command: null, engine: "deepseek", bundled: true },
    });

    const step1 = applyEvents("t", emptyLog, events.slice(0, 2));
    const incremental = applyEvents("t", step1, events.slice(2));
    expect(incremental.items[0]).toMatchObject({
      kind: "notice",
      tone: "error",
      runEngine: "deepseek",
      signIn: { command: null, engine: "deepseek", bundled: true },
    });
  });

  it("projects external CLI sign-in command and avoids leaking unkeyed sign-in metadata into later runs", () => {
    const log = applyEvents("t", emptyLog, [
      { ...ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r1" }), run_id: "r1" },
      {
        ...ev(2, {
          type: "CUSTOM",
          name: "engine.sign_in_required",
          value: { command: "claude auth login", engine: "claude", bundled: false },
        }),
        run_id: "r1",
      },
      {
        ...ev(3, {
          type: "RUN_ERROR",
          message: "This engine is not signed in. Run `claude auth login`, then try again.",
          code: "engine_failed",
        }),
        run_id: "r1",
      },
      { ...ev(4, { type: "RUN_STARTED", threadId: "t", runId: "r2" }), run_id: "r2" },
      { ...ev(5, { type: "RUN_ERROR", message: "Process crashed.", code: "engine_failed" }), run_id: "r2" },
    ]);
    expect(log.items[0]).toMatchObject({
      kind: "notice",
      runId: "r1",
      runEngine: "claude",
      signIn: { command: "claude auth login", engine: "claude", bundled: false },
    });
    expect(log.items[1]).toMatchObject({
      kind: "notice",
      runId: "r2",
    });
    expect(log.items[1]?.kind === "notice" ? log.items[1].signIn : undefined).toBeUndefined();
    expect(log.items[1]?.kind === "notice" ? log.items[1].runEngine : undefined).toBeUndefined();
  });
});
