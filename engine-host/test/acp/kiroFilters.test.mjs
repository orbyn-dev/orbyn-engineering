import assert from "node:assert/strict";
import { test } from "node:test";
import { makeCloudConfigFilter, makeSteeringNoteFilter } from "../../src/families/kiroFilters.mjs";
import { kiroOptions } from "./replayKiro.mjs";

// The filters adapt T3 Code's provider-kiro adapter (MIT, Copyright (c) 2026 T3 Tools Inc., commit
// 9168ca73d02003557725430b515b44e1551544af). The recorded sessions run them through the real
// family in acpKiro.test.mjs; these cases cover splits a recording does not hold.

const chunk = (text) => ({ sessionUpdate: "agent_message_chunk", content: { type: "text", text } });
const info = (kind) => ({ sessionUpdate: "session_info_update", _meta: { kiro: { kind } } });
const text = (updates) => updates.map((update) => update.content?.text ?? "").join("");

test("the cloud-config call and its updates are dropped, other tool calls are not", () => {
  const drop = makeCloudConfigFilter();
  const cloud = { sessionUpdate: "tool_call", toolCallId: "c1", _meta: { kiro: { toolId: "fetch_cloud_config" } } };
  assert.equal(drop("s", cloud), true);
  assert.equal(drop("s", { sessionUpdate: "tool_call_update", toolCallId: "c1", status: "in_progress" }), true);
  assert.equal(drop("s", { sessionUpdate: "tool_call_update", toolCallId: "c1", status: "completed" }), true);
  assert.equal(drop("s", { sessionUpdate: "tool_call_update", toolCallId: "c1", status: "completed" }), false, "forgotten once done");
  assert.equal(drop("s", { sessionUpdate: "tool_call", toolCallId: "t1", _meta: { kiro: { toolId: "execute_bash" } } }), false);
  assert.equal(drop("s", { sessionUpdate: "tool_call_update", toolCallId: "t1", status: "completed" }), false);
  assert.equal(drop("s", chunk("hi")), false);
});

test("a cloud-config call of one session never hides the same call id in another", () => {
  const drop = makeCloudConfigFilter();
  drop("a", { sessionUpdate: "tool_call", toolCallId: "c1", _meta: { kiro: { toolId: "fetch_cloud_config" } } });
  assert.equal(drop("b", { sessionUpdate: "tool_call_update", toolCallId: "c1", status: "failed" }), false);
});

test("text is untouched until a steer is injected", () => {
  const notes = makeSteeringNoteFilter();
  assert.deepEqual(notes.apply("s", chunk("[STEERING steer-x: y]")), [chunk("[STEERING steer-x: y]")]);
});

test("the note is cut out wherever the chunks split it, and the text before it is trimmed", () => {
  const notes = makeSteeringNoteFilter();
  notes.apply("s", info("steering_injected"));
  const out = ["done\n\n[STEE", "RING steer-1: a ", "b", "] after"].flatMap((piece) => notes.apply("s", chunk(piece)));
  assert.equal(text(out), "done after");
});

test("a held bracket that never becomes the note is sent when the steering clears", () => {
  const notes = makeSteeringNoteFilter();
  notes.apply("s", info("steering_injected"));
  assert.equal(text(notes.apply("s", chunk("see [STEER"))), "see");
  const cleared = notes.apply("s", info("steering_cleared"));
  assert.equal(text(cleared), " [STEER");
  assert.equal(cleared.at(-1).sessionUpdate, "session_info_update");
  assert.equal(text(notes.apply("s", chunk("later [STEER"))), "later [STEER");
});

test("a chunk that is only note is dropped", () => {
  const notes = makeSteeringNoteFilter();
  notes.apply("s", info("steering_injected"));
  notes.apply("s", chunk("x[STEERING steer-1: "));
  assert.deepEqual(notes.apply("s", chunk("all note")), []);
});

test("kiroOptions defaults to an empty list when options are omitted", () => {
  const empty = kiroOptions();
  assert.deepEqual(empty.state, []);
  assert.equal(empty.current("mode"), undefined);
});
