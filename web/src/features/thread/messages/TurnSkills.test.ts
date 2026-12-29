import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { createElement } from "react";
import { expect, it } from "vitest";
import { invoiceSkillsLog, projects, threads } from "../../../../mock/fixtures";
import type { JsonValue, WireThreadEvent } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { arrangeTimeline } from "../../../product/timeline/timeline";
import { TurnSkills, turnSkills, useTurnSkills } from "./TurnSkills";

const thread = "t-done";
const run = "r-export";
const revision = "a41c9e2c0ffee0123456789abcdef0123456789a";
const payload = { skill_id: "invoice-export", source: "library", digest: "7a".repeat(32), library_revision: revision };
const wire = (seq: number, event: WireThreadEvent["event"]): WireThreadEvent => ({
  thread_id: thread, run_id: run, ts: "2026-07-12T03:00:00Z", seq, event,
});
const start = wire(1, { type: "RUN_STARTED", threadId: thread, runId: run });
const loaded = (seq: number, value: JsonValue = payload) => wire(seq, { type: "CUSTOM", name: "skill.loaded", value });

it("ties the first exact receipt to its own turn and leaves a plain skill mention alone", () => {
  const events = invoiceSkillsLog();
  const skills = turnSkills(events, thread);
  expect(skills.has("r-mention")).toBe(false);
  expect(skills.get(run)).toEqual([{
    id: "invoice-export", source: "Library", revision, digest: payload.digest, seq: 13,
  }]);
  expect(skills.get("r-done")).toEqual([
    { id: "invoice-export", source: "Device", revision: null, digest: "8b".repeat(32), seq: 23 },
    { id: "csv-review", source: "Device", revision: null, digest: "8b".repeat(32), seq: 24 },
  ]);
  expect(turnSkills(events, "another-thread").size).toBe(0);
});

it("keeps different revisions, served bytes and provenance separate even for identical skill names", () => {
  const events = [
    start, loaded(2), loaded(3), loaded(4, { ...payload, library_revision: null }),
    loaded(5, { ...payload, digest: "ef".repeat(32) }),
    loaded(6, { ...payload, source: "device", library_revision: null }),
  ];
  expect(turnSkills(events, thread).get(run)?.map((item) => item.seq)).toEqual([2, 4, 5, 6]);
});

it("keeps two referenced files of the same skill separate", () => {
  const events = [
    start, loaded(2, { ...payload, file: "SKILL.md" }),
    loaded(3, { ...payload, file: "references/guide.md" }),
  ];
  expect(turnSkills(events, thread).get(run)?.map((item) => item.seq)).toEqual([2, 3]);
});

it("ignores malformed receipts, raw paths, extra private fields and other event names", () => {
  const invalid: JsonValue[] = [
    null, [], "invoice-export", {}, { ...payload, skill_id: "" },
    { ...payload, skill_id: "/private/work/SKILL.md" }, { ...payload, skill_id: "C:\\private\\SKILL.md" },
    { ...payload, skill_id: "foo\nbar" }, { ...payload, path: "/private/work" },
    { ...payload, body: "private source" }, { ...payload, source: "external" },
    { ...payload, digest: "short" }, { ...payload, library_revision: "main" },
    { ...payload, source: "device" },
  ];
  const events = [start, ...invalid.map((value, index) => loaded(index + 2, value)),
    wire(40, { type: "CUSTOM", name: "skill.search", value: payload })];
  expect(turnSkills(events, thread).size).toBe(0);
});

it("requires matching run and thread identity on the start and receipt, with no rewound evidence", () => {
  for (const events of [
    [loaded(2)],
    [{ ...start, thread_id: "other" }, loaded(2)],
    [{ ...start, run_id: "other" }, loaded(2)],
    [wire(1, { type: "RUN_STARTED", threadId: "other", runId: run }), loaded(2)],
    [wire(1, { type: "RUN_STARTED", threadId: thread, runId: "other" }), loaded(2)],
    [start, { ...loaded(2), run_id: null }],
    [start, { ...loaded(2), run_id: "other" }],
    [start, { ...loaded(2), thread_id: "other" }],
    [start, loaded(2.5)],
    [start, loaded(2), loaded(2)],
    [start, loaded(2), { ...start, seq: 3 }],
    [start, wire(2, { type: "RUN_FINISHED", threadId: thread, runId: run, outcome: { type: "success" } }), loaded(3)],
    [start, loaded(2), wire(3, { type: "CUSTOM", name: "thread.rewound", value: { through: 1 } })],
  ]) {
    expect(turnSkills(events, thread).size).toBe(0);
  }
});

it("places a receipt only once per trusted local turn and withdraws it on scope loss", () => {
  const events = invoiceSkillsLog();
  const log = applyEvents(thread, emptyLog, events);
  const entries = arrangeTimeline(log.items, log.runs, null);
  const source = threads().find((item) => item.id === thread)!;
  const ready = { data: projects, error: null, loading: false };
  navigate({ name: "thread", id: thread });
  useWorkspace.setState({ threads: { [thread]: source }, projects: ready });
  useConnection.setState({ remote: false });
  const { result, rerender } = renderHook((rows) => useTurnSkills(thread, events, rows), { initialProps: entries });
  const user = entries.find((entry) => entry.kind === "message" && entry.runId === run && entry.role === "user")!;
  const reply = entries.find((entry) => entry.kind === "message" && entry.runId === run && entry.role === "assistant")!;
  expect(result.current.size).toBe(2);
  expect(result.current.get(user.key)).toMatchObject({ runId: run, before: false });
  expect(result.current.has(reply.key)).toBe(false);
  rerender([reply]);
  expect(result.current.get(reply.key)).toMatchObject({ runId: run, before: true });
  act(() => useConnection.setState({ remote: true }));
  expect(result.current.size).toBe(0);
  act(() => useConnection.setState({ remote: false }));
  act(() => useWorkspace.setState({ threads: { [thread]: { ...source, imported_at: "2026-07-12T03:00:00Z" } } }));
  expect(result.current.size).toBe(0);
  act(() => useWorkspace.setState({
    threads: { [thread]: source }, projects: { ...ready, data: projects.map((item) => ({ ...item, trusted: false })) },
  }));
  expect(result.current.size).toBe(0);
  act(() => useWorkspace.setState({ projects: ready }));
  expect(result.current.size).toBe(1);
});

it("reuses the load index during tool streaming and rebuilds it for late receipts and rewinds", () => {
  const first = applyEvents(thread, emptyLog, [
    start, loaded(2), wire(4, { type: "TOOL_CALL_START", toolCallId: "read", toolCallName: "Read" }),
  ]);
  expect(first.skillEvents).toEqual([start, loaded(2)]);
  const delta = wire(5, { type: "TOOL_CALL_ARGS", toolCallId: "read", delta: "{}" });
  const streaming = applyEvents(thread, first, [delta]);
  expect(streaming.skillEvents).toBe(first.skillEvents);
  expect(streaming.events.at(-1)).toEqual(delta);
  const late = loaded(3, { ...payload, skill_id: "Invoice dates · 日付" });
  const caughtUp = applyEvents(thread, streaming, [late]);
  expect(caughtUp.skillEvents).toEqual([start, loaded(2), late]);
  expect(turnSkills(caughtUp.skillEvents!, thread).get(run)?.map((item) => item.id))
    .toEqual(["invoice-export", "Invoice dates · 日付"]);
  const rewind = wire(6, { type: "CUSTOM", name: "thread.rewound", value: { through: 1 } });
  const rewound = applyEvents(thread, caughtUp, [rewind]);
  expect(rewound.skillEvents).not.toBe(caughtUp.skillEvents);
  expect(turnSkills(rewound.skillEvents!, thread).size).toBe(0);
  expect(rewound.events).toContainEqual(late);
});

it("starts each skill's Activity button accessible name with its visible See in Activity label", () => {
  const { container } = render(createElement(TurnSkills, {
    threadId: thread,
    runId: "r-a11y",
    before: false,
    skills: [
      { id: "invoice-export", source: "Library", revision, digest: payload.digest, seq: 13 },
      { id: "csv-review", source: "Device", revision: null, digest: "8b".repeat(32), seq: 24 },
    ],
  }));
  const details = container.querySelector("details") as HTMLDetailsElement;
  details.open = true;
  fireEvent(details, new Event("toggle"));
  for (const id of ["invoice-export", "csv-review"]) {
    const button = screen.getByRole("button", { name: `See in Activity: ${id}` });
    expect(button).toHaveTextContent("See in Activity");
    expect(button.getAttribute("aria-label")?.startsWith("See in Activity")).toBe(true);
  }
});
