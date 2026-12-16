import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { museLimits, museModels, museSubscription, parseCompactCommand } from "../../src/families/muse.mjs";
import { replayMuse } from "./replayMuse.mjs";
import { handshake, settle } from "../support/harness.mjs";
import { boot, fixture, open, replayHost, runs } from "./museHelpers.mjs";

// Synthetic scenarios: the recorded session and turn framing from the permission transcript, then frames
// written here. They cover requests T3's fixtures do not hold, so they pin this adapter, not Muse.
const base = readFileSync(fixture("permission"), "utf8").trim().split("\n").map((l) => JSON.parse(l));
const IDS = base[0].metadata.commandIds.flat();
const SID = IDS[0];
const TURN = IDS[2];
const frameOf = (entry) => entry.frame;
const head = base.slice(0, 9); // header, host_start, initialize, initialized, session/start and its answers
const inbound = (label, frame) => ({ type: "emit_inbound", label, frame });
const outboundEntry = (label, frame) => ({ type: "expect_outbound", label, frame });
const note = (method, params) => inbound(method, { jsonrpc: "2.0", method, params: { sessionId: SID, ...params } });
const turnStart = (text = "hi") => [
  outboundEntry("turn/start", { jsonrpc: "2.0", id: 3, method: "turn/start", params: { sessionId: SID, input: [{ type: "text", text }], workspaceRoots: ["<workspace>"], ifBusy: "queue", commandId: TURN } }),
  inbound("response:turn/start", { jsonrpc: "2.0", id: 3, result: { commandId: TURN, status: "accepted", turnId: TURN, startedNewTurn: true, disposition: "started" } }),
  note("turn/started", { turnId: TURN, commandId: TURN }),
];
const completed = (terminal = "completed", extra = {}) => note("turn/completed", { turnId: TURN, terminal, ...extra });
const ask = (approvalId, choices, extra = {}) => ({ approvalId, turnId: TURN, toolName: "bash", rawArgs: "{}", subject: { kind: "shell", command: "x" }, currentRequirementId: { approvalId, sourceIndex: 0 }, availableChoices: choices, ...extra });

async function synthetic(body, options = {}) {
  const { replay, h } = replayHost([...head, ...body]);
  await handshake(h);
  await open(h, options);
  return { replay, h };
}

test("only always-allow offered: allow is answered with the reject choice, never the persistent one", async () => {
  const choices = [
    { choiceId: "allow_session", label: "Allow for the session", decision: "approvedForSession", scope: "session" },
    { choiceId: "allow_local_prefix", label: "Always", decision: "approvedPolicyAmendment", scope: "localPersistent" },
    { choiceId: "abort", label: "Reject", decision: "abort", scope: "once" },
  ];
  const body = [
    ...turnStart(),
    note("approval/requested", ask("a1", choices)),
    outboundEntry("approval/decide", { jsonrpc: "2.0", id: 4, method: "approval/decide", params: { sessionId: SID, approvalId: "a1", requirementId: { approvalId: "a1", sourceIndex: 0 }, choiceId: "abort", commandId: IDS[3] } }),
    inbound("response:approval/decide", { jsonrpc: "2.0", id: 4, result: { commandId: IDS[3], status: "accepted", approvalId: "a1", terminal: true } }),
    completed(),
  ];
  const { replay, h } = await synthetic(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);
  const frame = await h.next((f) => f.type === "permission");
  h.send({ id: 4, type: "respond", requestId: frame.requestId, decision: { behavior: "allow" } });
  await h.next((f) => f.id === 4);
  await h.next((f) => f.type === "runDone");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("a second stage of the same approval is a new permission frame", async () => {
  const once = [{ choiceId: "allow_once", label: "Allow once", decision: "approved", scope: "once" }, { choiceId: "abort", label: "Reject", decision: "abort", scope: "once" }];
  const decide = (id, cmd, index) => [
    outboundEntry("approval/decide", { jsonrpc: "2.0", id, method: "approval/decide", params: { sessionId: SID, approvalId: "a1", requirementId: { approvalId: "a1", sourceIndex: index }, choiceId: "allow_once", commandId: cmd } }),
    inbound("response:approval/decide", { jsonrpc: "2.0", id, result: { commandId: cmd, status: "accepted", approvalId: "a1", terminal: index === 1 } }),
  ];
  const stage = (index) => ask("a1", once, { currentRequirementId: { approvalId: "a1", sourceIndex: index } });
  const body = [...turnStart(), note("approval/requested", stage(0)), ...decide(4, IDS[3], 0), note("approval/updated", stage(0)), note("approval/updated", stage(1)), ...decide(5, IDS[4], 1), note("approval/resolved", { approvalId: "a1", decision: "approved" }), completed()];
  const { replay, h } = await synthetic(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);
  const first = await h.next((f) => f.type === "permission");
  h.send({ id: 4, type: "respond", requestId: first.requestId, decision: { behavior: "allow" } });
  await h.next((f) => f.id === 4);
  const second = await h.next((f) => f.type === "permission");
  assert.notEqual(second.requestId, first.requestId);
  assert.equal(second.input.currentRequirementId.sourceIndex, 1);
  h.send({ id: 5, type: "respond", requestId: second.requestId, decision: { behavior: "allow" } });
  await h.next((f) => f.id === 5);
  await h.next((f) => f.type === "runDone");
  assert.equal(h.all.filter((f) => f.type === "permission").length, 2);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("steer sends turn/steer for the running turn and reports queued or rejected", async () => {
  const body = [
    ...turnStart(),
    outboundEntry("turn/steer", { jsonrpc: "2.0", id: 4, method: "turn/steer", params: { sessionId: SID, expectedTurnId: TURN, input: [{ type: "text", text: "also this" }], commandId: IDS[3] } }),
    inbound("response:turn/steer", { jsonrpc: "2.0", id: 4, result: { commandId: IDS[3], status: "accepted", turnId: TURN } }),
    outboundEntry("turn/steer", { jsonrpc: "2.0", id: 5, method: "turn/steer", params: { sessionId: SID, expectedTurnId: TURN, input: [{ type: "text", text: "late" }], commandId: IDS[4] } }),
    inbound("response:turn/steer", { jsonrpc: "2.0", id: 5, error: { code: -32010, message: "turn is not running", data: { kind: "notFound" } } }),
  ];
  const { replay, h } = await synthetic(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);
  h.send({ id: 4, type: "steer", sendId: 3, messageId: "m1", text: "also this" });
  assert.deepEqual((await h.next((f) => f.id === 4)).result, { outcome: "accepted", messageId: "m1" });
  h.send({ id: 5, type: "steer", sendId: 3, messageId: "m2", text: "late" });
  assert.deepEqual((await h.next((f) => f.id === 5)).result, { outcome: "rejected", messageId: "m2" });
  assert.deepEqual(replay.failures, []);
  h.send({ id: 6, type: "steer", sendId: 99, messageId: "m3", text: "x" });
  assert.equal((await h.next((f) => f.id === 6)).result.outcome, "rejected");
});

test("a question is a frame and its answers go to userInput/answer", async () => {
  const body = [
    ...turnStart(),
    note("userInput/requested", { userInputId: "u1", turnId: TURN, questions: [{ id: "q1", header: "Pick", question: "Which color?", options: [{ label: "Red" }, { label: "Blue" }], selection: { mode: "single" } }] }),
    outboundEntry("userInput/answer", { jsonrpc: "2.0", id: 4, method: "userInput/answer", params: { sessionId: SID, userInputId: "u1", answers: [{ questionId: "q1", selectedLabel: "Blue" }], commandId: IDS[3] } }),
    inbound("response:userInput/answer", { jsonrpc: "2.0", id: 4, result: { commandId: IDS[3], status: "accepted" } }),
    note("userInput/settled", { userInputId: "u1" }),
    completed(),
  ];
  const { replay, h } = await synthetic(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);
  const q = await h.next((f) => f.type === "question");
  assert.equal(q.sendId, 3);
  assert.equal(q.input.questions[0].question, "Which color?");
  h.send({ id: 4, type: "respond", requestId: q.requestId, decision: { answers: { "Which color?": "Blue" } } });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);
  assert.equal((await h.next((f) => f.type === "runDone")).result.reason, "completed");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("a failed turn maps its quota to rate_limit with a reset time and a plain sentence", async () => {
  const body = [...turnStart(), completed("failed", { error: { message: "Usage limit reached", quota: { resetsAtMs: 1_800_000_000_000 } } })];
  const { h } = await synthetic(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);
  const done = await h.next((f) => f.type === "runDone");
  assert.equal(done.ok, false);
  assert.equal(done.result.reason, "failed");
  assert.equal(done.error.cause.kind, "rate_limit");
  assert.deepEqual(done.result.retry, { why: "rate_limit", resetsAt: 1_800_000_000 });
  assert.equal(done.error.method, "send");
});

test("usage from the turn counters is reported on completion", async () => {
  const usage = { inputTokens: 10, outputTokens: 5, cachedTokens: 2, reasoningTokens: 1, cacheReadTokens: 2 };
  const body = [...turnStart(), completed("completed", { usage })];
  const { h } = await synthetic(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);
  const done = await h.next((f) => f.type === "runDone");
  assert.deepEqual(done.result.usage, { inputTokens: 10, outputTokens: 5, cachedInputTokens: 2, reasoningTokens: 1 });
});

test("the engine process exiting mid-run fails the run once and marks the thread broken", async () => {
  const { replay, h } = await synthetic([...turnStart()]);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);
  replay.exit();
  const done = await h.next((f) => f.type === "runDone");
  assert.equal(done.ok, false);
  assert.equal(done.result.threadDisposition, "broken");
  assert.equal(done.error.cause.kind, "engine");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  h.send({ id: 4, type: "send", sessionId: "s", message: "again" });
  const refused = await h.next((f) => f.id === 4);
  assert.equal(refused.error.cause.kind, "session_lost");
});

test("closeSession mid-run interrupts the turn and ends the run cancelled, once", async () => {
  const body = [
    ...turnStart(),
    outboundEntry("turn/interrupt", { jsonrpc: "2.0", id: 4, method: "turn/interrupt", params: { sessionId: SID, turnId: TURN, commandId: IDS[3] } }),
    inbound("response:turn/interrupt", { jsonrpc: "2.0", id: 4, result: { commandId: IDS[3], status: "accepted", turnId: TURN } }),
  ];
  const { replay, h } = await synthetic(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);
  h.send({ id: 4, type: "closeSession", sessionId: "s" });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);
  const done = await h.next((f) => f.type === "runDone");
  assert.equal(done.result.reason, "cancelled");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.ok(replay.closed(), "the muse serve process was shut down");
});

test("resume asks Muse for the stored session and sets the approval mode", async () => {
  const resume = [
    outboundEntry("session/resume", { jsonrpc: "2.0", id: 2, method: "session/resume", params: { sessionId: "old-session", excludeItems: true, permissionProfile: ":ask-me", commandId: IDS[0] } }),
    inbound("response:session/resume", { jsonrpc: "2.0", id: 2, result: { session: { sessionId: "old-session" } } }),
    outboundEntry("session/setApprovalMode", { jsonrpc: "2.0", id: 3, method: "session/setApprovalMode", params: { sessionId: "old-session", mode: "promptUnmatched", commandId: IDS[1] } }),
    inbound("response:session/setApprovalMode", { jsonrpc: "2.0", id: 3, result: { commandId: IDS[1], status: "accepted" } }),
  ];
  const replay = replayMuse([...base.slice(0, 5), ...resume]);
  const h = boot({ spawn: replay.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "resume", engineSessionId: "old-session", sessionId: "s", cwd: "/work", options: {} });
  const res = await h.next((f) => f.id === 2);
  assert.deepEqual(res.result, { engineSessionId: "old-session" });
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("resume of a session Muse no longer has is session_lost", async () => {
  const resume = [
    outboundEntry("session/resume", { jsonrpc: "2.0", id: 2, method: "session/resume", params: { sessionId: "gone", excludeItems: true, permissionProfile: ":ask-me", commandId: IDS[0] } }),
    inbound("response:session/resume", { jsonrpc: "2.0", id: 2, error: { code: -32004, message: "session not found", data: { kind: "sessionNotFound" } } }),
  ];
  const replay = replayMuse([...base.slice(0, 5), ...resume]);
  const h = boot({ spawn: replay.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "resume", engineSessionId: "gone", sessionId: "s", cwd: "/work", options: {} });
  const res = await h.next((f) => f.id === 2);
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "session_lost");
  assert.ok(replay.closed(), "the failed open stopped its process");
});

test("close stops every muse serve process", async () => {
  const { replay, h } = await synthetic([]);
  h.send({ id: 5, type: "close" });
  await h.next((f) => f.id === 5);
  await settle();
  assert.ok(replay.closed());
});

test("requests the family does not implement are UnsupportedRequest", async () => {
  const { h } = await synthetic([]);
  for (const [i, type] of ["fork", "rollback", "stopTask"].entries()) {
    h.send({ id: 10 + i, type, sessionId: "s" });
    const res = await h.next((f) => f.id === 10 + i);
    assert.equal(res.error.cause.name, "UnsupportedRequest", type);
  }
});

void frameOf;


// Read-only readers. Shapes follow T3 Code's provider-muse modelCatalog, protocol (MuseSubscriptionUsage) and
// usageLimits tests (MIT, test/fixtures/NOTICE); the connection below is a hand-written fake, not a recording.
const REPORT = { observedAtMs: 1791447762610, tier: " tier-1 ", window: { usedPercent: 0, windowDurationMins: 300, resetsAtMs: 1791465557000 }, weekly: { usedPercent: 105, resetsAtMs: 1791763200000 } };

function fakeMuse({ catalog, notify = [], fail } = {}) {
  const state = { spawned: 0, closed: 0, requests: [], handlers: [] };
  const spawn = () => {
    state.spawned++;
    return {
      async initialize() {
        const connection = {
          onNotification: (fn) => state.handlers.push(fn),
          onProtocolError() {},
          onServerRequest() {},
          closed: new Promise(() => {}),
          mintCommandId: () => "cmd-1",
          async request(method, params) {
            state.requests.push([method, params]);
            if (fail) throw fail;
            return catalog;
          },
          async command(method) {
            state.requests.push([method]);
            return { session: { sessionId: "cmd-1" } };
          },
        };
        return { connection, initializeResult: { schema: { version: 1 } }, exited: new Promise(() => {}), close: async () => void state.closed++ };
      },
      async close() {
        state.closed++;
      },
    };
  };
  return { spawn, state };
}

test("models lists the catalog with efforts from a throwaway process that is closed again", async () => {
  const catalog = {
    providerId: "meta",
    models: [
      { modelId: "muse-spark-1.3", displayLabel: "muse-spark-1.3", providerId: "meta", isDefault: true, variants: ["low", "xhigh", "bogus"], defaultReasoningEffort: "xhigh", reasoningEffortVariants: [{ tier: "low", description: "Fast" }] },
      { modelId: "muse-wonder-1.0", displayLabel: "Wonder", providerId: "meta", isDefault: false, variants: "unknown" },
      { modelId: "muse-spark-1.3", displayLabel: "dup", providerId: "meta", isDefault: false },
      { modelId: "other", displayLabel: "Other", providerId: "else", isDefault: false },
    ],
  };
  const f = fakeMuse({ catalog });
  const h = boot({ spawn: f.spawn });
  await handshake(h);
  h.send({ id: 5, type: "models", cwd: "/work" });
  const res = await h.next((x) => x.id === 5);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result.models.map((m) => [m.id, m.name, m.isDefault, m.defaultEffort]), [["muse-spark-1.3", "Muse Spark 1.3", true, "xhigh"], ["muse-wonder-1.0", "Wonder", false, "high"]]);
  assert.deepEqual(res.result.models[0].efforts, [{ id: "low", label: "Low", description: "Fast" }, { id: "xhigh", label: "Extra High", isDefault: true }]);
  assert.deepEqual(res.result.models[1].efforts.map((e) => e.id), ["low", "medium", "high", "xhigh", "max"]);
  assert.deepEqual(f.state.requests, [["model/list", {}]]);
  assert.equal(f.state.spawned, 1);
  assert.equal(f.state.closed, 1);
});

test("models refuses another provider's catalog and a failing process, and still closes it", async () => {
  const other = fakeMuse({ catalog: { providerId: "x", models: [] } });
  const a = boot({ spawn: other.spawn });
  await handshake(a);
  a.send({ id: 5, type: "models" });
  assert.equal((await a.next((x) => x.id === 5)).ok, false);
  assert.equal(other.state.closed, 1);
  const broken = fakeMuse({ fail: Object.assign(new Error("boom"), { name: "Error" }) });
  const b = boot({ spawn: broken.spawn });
  await handshake(b);
  b.send({ id: 5, type: "models" });
  assert.equal((await b.next((x) => x.id === 5)).ok, false);
  assert.equal(broken.state.closed, 1);
});

test("usage/changed is kept account-wide, validated and never forwarded; usage reports it as limit windows", async () => {
  const f = fakeMuse();
  const h = boot({ spawn: f.spawn });
  await handshake(h);
  await open(h);
  h.send({ id: 7, type: "usage", sessionId: "s" });
  assert.deepEqual((await h.next((x) => x.id === 7)).result, { usage: null, limits: null });
  f.state.handlers[0]({ method: "usage/changed", params: { ...REPORT, window: { usedPercent: -1 } } }); // malformed: dropped
  f.state.handlers[0]({ method: "usage/changed", params: REPORT });
  h.send({ id: 8, type: "usage" });
  const res = await h.next((x) => x.id === 8);
  assert.equal(res.ok, true);
  assert.deepEqual(res.result.limits, {
    checkedAt: new Date(1791447762610).toISOString(),
    windows: [
      { id: "session", kind: "session", label: "Session", usedPercent: 0, resetsAt: new Date(1791465557000).toISOString(), windowDurationMins: 300 },
      { id: "weekly", kind: "weekly", label: "Weekly", usedPercent: 100, resetsAt: new Date(1791763200000).toISOString(), windowDurationMins: 10080 },
    ],
    authLabel: "tier-1",
  });
  assert.equal(h.all.some((x) => x.type === "delta"), false);
  h.send({ id: 9, type: "usage", sessionId: "nope" });
  assert.equal((await h.next((x) => x.id === 9)).error.cause.name, "UnknownSession");
});

test("museSubscription, museLimits and museModels guard their input", () => {
  assert.equal(museSubscription({ ...REPORT, observedAtMs: 9e15 }), undefined);
  assert.equal(museSubscription(undefined), undefined);
  assert.equal(museLimits(museSubscription({ ...REPORT, tier: "  " })).authLabel, undefined);
  assert.deepEqual(museModels({ providerId: "meta", models: [{ modelId: "m", providerId: "meta", variants: [] }] }).models[0].efforts, []);
  assert.throws(() => museModels({ providerId: "x" }), /another provider/);
});

test("muse: /compact dispatches session/compact, handles accepted/noop/failure, and rejects steer/attachments", async () => {
  assert.deepEqual(parseCompactCommand("/compact"), {});
  assert.deepEqual(parseCompactCommand(" /COMPACT now "), { customInstructions: "now" });
  assert.equal(parseCompactCommand("/compacting"), null);

  let compactResponse = { status: "accepted" };
  const commands = [];
  const state = { handlers: [] };
  const spawn = () => ({
    async initialize() {
      const connection = {
        onNotification: (fn) => state.handlers.push(fn),
        onProtocolError() {},
        onServerRequest() {},
        closed: new Promise(() => {}),
        mintCommandId: () => "cmd-compact-1",
        async request() { return {}; },
        async command(method, params) {
          commands.push([method, params]);
          if (method === "session/compact") return compactResponse;
          return { session: { sessionId: "cmd-compact-1" } };
        },
      };
      return { connection, initializeResult: { schema: { version: 1 } }, exited: new Promise(() => {}), close: async () => {} };
    },
    async close() {},
  });
  const h = boot({ spawn });
  await handshake(h);
  await open(h);

  h.send({ id: 3, type: "send", sessionId: "s", message: { text: "/compact", attachments: [{ path: "/tmp/a.txt" }] } });
  const badAttach = await h.next((f) => f.id === 3);
  assert.equal(badAttach.ok, false);
  assert.equal(badAttach.error.cause.name, "InvalidAttachment");

  compactResponse = { status: "noop", reason: "nothing to compact" };
  h.send({ id: 4, type: "send", sessionId: "s", message: "/compact" });
  const noopRes = await h.next((f) => f.id === 4);
  assert.equal(noopRes.ok, false);
  assert.match(noopRes.error.cause.message, /nothing to compact/);

  compactResponse = { status: "accepted" };
  h.send({ id: 5, type: "send", sessionId: "s", message: "/compact" });
  const accepted = await h.next((f) => f.id === 5);
  assert.equal(accepted.ok, true);
  assert.ok(commands.some(([m]) => m === "session/compact"));

  h.send({ id: 6, type: "steer", sendId: 5, messageId: "m-1", text: "hi" });
  assert.deepEqual((await h.next((f) => f.id === 6)).result, { outcome: "rejected", messageId: "m-1" });

  state.handlers[0]({ method: "item/started", params: { sessionId: "cmd-compact-1", item: { kind: "compaction", itemId: "cmp-1", status: "inProgress" } } });
  state.handlers[0]({ method: "item/completed", params: { sessionId: "cmd-compact-1", item: { kind: "compaction", itemId: "cmp-1", status: "completed", outcome: "compacted", text: "summary" } } });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 5);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "completed");

  h.send({ id: 7, type: "send", sessionId: "s", message: "/compact" });
  assert.equal((await h.next((f) => f.id === 7)).ok, true);
  state.handlers[0]({ method: "item/completed", params: { sessionId: "cmd-compact-1", item: { kind: "compaction", itemId: "cmp-2", status: "completed", outcome: "skipped", reason: "too small" } } });
  const failed = await h.next((f) => f.type === "runDone" && f.sendId === 7);
  assert.equal(failed.ok, false);
  assert.match(failed.error.cause.message, /too small/);
});
