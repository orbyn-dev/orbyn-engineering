import { describe, expect, it } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../projection";
import { arrangeTimeline } from "../timeline";

const ev = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t",
  run_id: "r",
  ts: "2026-10-31T10:00:00Z",
  event,
});

describe("engine.warning", () => {
  it("projects a visible notice and attention work-log entry and keeps it after the turn", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "CUSTOM", name: "engine.warning", value: { message: "retired-model is not available, so this turn runs on fallback-model." } }),
      ev(3, { type: "CUSTOM", name: "engine.warning", value: {} }),
      ev(4, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);
    expect(log.items.filter((item) => item.kind === "notice")).toEqual([
      { key: "notice:2", seq: 2, ts: "2026-10-31T10:00:00Z", runId: "r", kind: "notice", tone: "neutral", text: "retired-model is not available, so this turn runs on fallback-model.", code: "engine_warning" },
      { key: "notice:3", seq: 3, ts: "2026-10-31T10:00:00Z", runId: "r", kind: "notice", tone: "neutral", text: "The engine reported a warning.", code: "engine_warning" },
    ]);
    expect(log.timeline.filter((entry) => entry.label === "Engine warning")).toEqual([
      { seq: 2, ts: "2026-10-31T10:00:00Z", label: "Engine warning", detail: "retired-model is not available, so this turn runs on fallback-model.", tone: "attention" },
      { seq: 3, ts: "2026-10-31T10:00:00Z", label: "Engine warning", detail: "The engine reported a warning.", tone: "attention" },
    ]);
    // Routine notices fold into the finished turn; a fallback warning stays readable.
    const finished = arrangeTimeline(log.items, log.runs, null);
    expect(finished.filter((entry) => entry.kind === "notice").map((entry) => entry.kind === "notice" ? entry.text : null)).toEqual([
      "retired-model is not available, so this turn runs on fallback-model.",
      "The engine reported a warning.",
    ]);
  });

  it("adds no notice or work-log entry when the warning is absent", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);
    expect(log.items.filter((item) => item.kind === "notice")).toEqual([]);
    expect(log.timeline.filter((entry) => entry.label === "Engine warning")).toEqual([]);
  });
});

describe("turn model details", () => {
  const start = ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" });
  const selection = ev(2, { type: "CUSTOM", name: "engine.selection", value: { model: "Vega", effort: "medium" } });
  const route = (attempt = 1, model = "Vega") => ev(3, { type: "CUSTOM", name: "engine.routing", value: {
    attempt, requested: { model: "Atlas", effort: "high" }, driver: { model, effort: "medium" },
    fallback: "model_unavailable", confirmed: "untrusted",
  } });
  const finish = ev(6, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } });
  it("joins the same selection across batches and a reordered replay without inventing provider evidence", () => {
    const first = applyEvents("t", emptyLog, [start, selection]);
    const completed = applyEvents("t", first, [route(), finish]);
    const replay = applyEvents("t", applyEvents("t", emptyLog, [start, route(), finish]), [selection, route()]);
    expect(completed.runs.r?.routing).toEqual([{
      attempt: 1, requested: { model: "Atlas", effort: "high" }, driver: { model: "Vega", effort: "medium" },
      fallback: "model_unavailable",
    }]);
    expect(replay.runs).toEqual(completed.runs);
    expect(first.runs.r?.routing).toBeUndefined();
    expect(completed.items).toEqual([]);
  });

  it("keeps attempts separate and rejects later replacements and closed-run events", () => {
    const log = applyEvents("t", emptyLog, [start, selection, route(), { ...selection, seq: 4 }, { ...route(2), seq: 5 }, finish]);
    expect(log.runs.r?.routing?.map(row => row.attempt)).toEqual([1, 2]);
    const duplicate = applyEvents("t", emptyLog, [start, selection, route(), { ...selection, seq: 4 }, { ...route(), seq: 5 }, finish]);
    expect(duplicate.runs.r?.routing).toHaveLength(1);
    const closed = applyEvents("t", duplicate, [{ ...selection, seq: 7 }, { ...route(2), seq: 8 }]);
    expect(closed.runs.r?.routing).toHaveLength(1);
  });

  it("ignores legacy, conflicting, out-of-scope and incomplete receipts", () => {
    for (const events of [[selection], [route()], [selection, route(3)], [selection, route(1, "Other")],
      [selection, { ...route(), thread_id: "foreign" }], [{ ...selection, run_id: "foreign" }, route()],
      [selection, { ...route(), run_id: null }], [selection, { ...route(), seq: 5 }]]) {
      expect(applyEvents("t", emptyLog, [start, ...events]).runs.r?.routing).toBeUndefined();
    }
  });
});

describe("native Responses request and provider evidence", () => {
  const custom = (seq: number, name: string, value: Extract<AgUiEvent, { type: "CUSTOM" }>["value"]) =>
    ev(seq, { type: "CUSTOM", name, value });
  const driver = { model: "east:alias", effort: "high" };
  const start = ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" });
  const pair = (seq: number, attempt: number, enabled: boolean | string = true) => [
    custom(seq, "engine.selection", driver),
    custom(seq + 1, "engine.routing", { requested: driver, driver, attempt, responses_settings: enabled }),
  ];
  const receipt = { attempt: 1, sent: { model: "alias", effort: "high" }, reported: { effort: "medium" } };
  const response = custom(4, "engine.responses_settings", receipt);
  const finish = ev(9, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } });
  const read = (...events: WireThreadEvent[]) => applyEvents("t", emptyLog, [start, ...events]);
  it("preserves partial evidence across reload, replay and duplicate receipts without usage", () => {
    const first = read(...pair(2, 1));
    const other = custom(5, "engine.responses_settings", { ...receipt, reported: { model: "late" } });
    const joined = applyEvents("t", first, [response, other, finish]);
    const replay = applyEvents("t", read(response, other, finish), pair(2, 1));
    expect(joined.runs.r?.routing?.[0]).toMatchObject(receipt);
    expect(joined.runs.r?.routing?.[0]?.reported?.model).toBeUndefined();
    expect(joined.runs.r?.routing?.[0]?.fallback).toBeUndefined();
    expect(first.runs.r?.routing?.[0]?.sent).toBeUndefined();
    expect(replay.runs).toEqual(joined.runs);
    expect(joined.items).toEqual([]);
  });
  it("retains a marked default selection across batches until the driver resolves it, including on retry", () => {
    const defaults = (seq: number, attempt: number, enabled: boolean) => [
      custom(seq, "engine.selection", {}),
      custom(seq + 1, "engine.routing", { requested: {}, driver: {}, attempt, responses_settings: enabled }),
    ];
    expect(read(...defaults(2, 1, false), response).runs.r?.routing).toBeUndefined();
    const first = read(...defaults(2, 1, true));
    const second = applyEvents("t", first, [response, ...defaults(5, 2, true)]);
    const retry = custom(8, "engine.responses_settings", { attempt: 2, sent: { model: "Vega" }, reported: { model: "Nova" } });
    const replay = applyEvents("t", second, [{ ...response, seq: 7 }, retry, finish]);
    expect(replay.runs.r?.routing).toMatchObject([
      { ...receipt, requested: {}, driver: {} },
      { attempt: 2, requested: {}, driver: {}, sent: { model: "Vega" }, reported: { model: "Nova" } },
    ]);
    expect(first.runs.r?.routing?.[0]?.sent).toBeUndefined();
  });
  it("only attaches a response to the latest open attempt", () => {
    const retry = custom(8, "engine.responses_settings", { attempt: 2, sent: {}, reported: { model: "Nova" } });
    const log = read(...pair(2, 1), ...pair(4, 2), { ...response, seq: 7 }, retry, finish);
    expect(log.runs.r?.routing?.map(route => route.reported?.model)).toEqual([undefined, "Nova"]);
    expect(log.runs.r?.routing?.[0]?.sent).toBeUndefined();
  });
  it("rejects unmarked, out-of-scope, late and malformed evidence", () => {
    const name = "engine.responses_settings";
    for (const events of [
      [...pair(2, 1, false), response], [...pair(2, 1, "true"), response],
      [response, ...pair(5, 1)], [...pair(2, 1), finish, { ...response, seq: 10 }],
      [...pair(2, 1), { ...response, thread_id: "other" }], [...pair(2, 1), { ...response, run_id: "other" }],
      [...pair(2, 1), custom(4, name, { ...receipt, attempt: "1" })],
      [...pair(2, 1), custom(4, name, { ...receipt, reported: { model: "https://private" } })],
      [...pair(2, 1), custom(4, name, { ...receipt, sent: { effort: "x".repeat(257) } })],
      [...pair(2, 1), custom(4, name, { ...receipt, reported: null })],
    ]) {
      const route = read(...events).runs.r?.routing?.[0];
      expect(route).toBeDefined();
      expect(route?.sent).toBeUndefined();
      expect(route?.reported).toBeUndefined();
    }
  });
});
