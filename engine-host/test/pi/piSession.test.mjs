import assert from "node:assert/strict";
import { test } from "node:test";
import { settle as settleMs } from "../support/harness.mjs";
import { boot, endRun, expectClean, idleState, MODEL_STATE, open, piFor, ready, run, scriptedPi, startRun, synth, user } from "./piHelpers.mjs";

test("model and thinking level: set_model is sent with the provider and id Pi reported, and the thinking level is set after it", async () => {
  const { pi, res } = await synth(
    (frame, p) => {
      if (frame.type === "get_available_models") return p.ok(frame, { models: [{ provider: "openrouter/eu", id: "x/y" }, { provider: "other", id: "m" }] });
      if (frame.type === "set_model" || frame.type === "set_thinking_level") return p.ok(frame, {});
    },
    {},
    { model: "openrouter/eu/x/y", effort: "low" },
  );
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(
    pi.writes.map(({ id, ...f }) => f).filter((f) => f.type === "set_model" || f.type === "set_thinking_level"),
    [
      { type: "set_model", provider: "openrouter/eu", modelId: "x/y" },
      { type: "set_thinking_level", level: "low" },
    ],
  );
});

test("a model or thinking level that already matches Pi's live state is not set again", async () => {
  const { pi, res } = await synth(() => assert.fail("no other command"), {}, { model: `${MODEL_STATE.provider}/${MODEL_STATE.id}`, effort: "high" });
  assert.equal(res.ok, true);
  assert.deepEqual(pi.writes.map((f) => f.type), ["get_state", "get_entries"]);
});

test("a thinking level Pi does not have is refused before anything is sent to it", async () => {
  const { res, pi } = await synth(() => {}, {}, { effort: "turbo" });
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "invalid_request");
  assert.equal(pi.closed, true, "the process is stopped when open fails");
});

test("per-model thinking-level validation rejects efforts on non-reasoning models and excluded levels", async () => {
  const nonReasoning = { provider: "openai", id: "gpt-4o-mini", reasoning: false };
  const noReason = await synth(
    (frame, p) => {
      if (frame.type === "set_thinking_level") assert.fail("must not send set_thinking_level for non-reasoning model");
      if (frame.type === "get_available_models") return p.ok(frame, { models: [nonReasoning] });
    },
    { state: idleState({ model: nonReasoning, thinkingLevel: "off" }) },
    { effort: "high" },
  );
  assert.equal(noReason.res.ok, false);
  assert.equal(noReason.res.error.cause.kind, "invalid_request");
  assert.equal(noReason.pi.writes.some((f) => f.type === "set_thinking_level"), false);

  const restricted = {
    provider: "anthropic",
    id: "claude-wide",
    reasoning: true,
    thinkingLevelMap: { minimal: null, max: "max", xhigh: null },
  };
  for (const bad of ["minimal", "xhigh"]) {
    const rejected = await synth(
      (frame) => {
        if (frame.type === "set_thinking_level") assert.fail(`must not send excluded level ${bad}`);
      },
      { state: idleState({ model: restricted, thinkingLevel: "medium" }) },
      { effort: bad },
    );
    assert.equal(rejected.res.ok, false, bad);
    assert.equal(rejected.res.error.cause.kind, "invalid_request", bad);
  }

  const accepted = await synth(
    (frame, p) => {
      if (frame.type === "set_thinking_level") return p.ok(frame, {});
    },
    { state: idleState({ model: restricted, thinkingLevel: "medium" }) },
    { effort: "max" },
  );
  assert.equal(accepted.res.ok, true, JSON.stringify(accepted.res));
  assert.deepEqual(
    accepted.pi.writes.filter((f) => f.type === "set_thinking_level").map((f) => f.level),
    ["max"],
  );

  // Switching to a non-reasoning model rejects effort without sending set_thinking_level.
  const switched = await synth(
    (frame, p) => {
      if (frame.type === "get_available_models") return p.ok(frame, { models: [restricted, nonReasoning] });
      if (frame.type === "set_model") return p.ok(frame, nonReasoning);
      if (frame.type === "set_thinking_level") assert.fail("must not send set_thinking_level after switching to non-reasoning model");
    },
    { state: idleState({ model: restricted, thinkingLevel: "medium" }) },
    { model: "openai/gpt-4o-mini", effort: "low" },
  );
  assert.equal(switched.res.ok, false);
  assert.equal(switched.res.error.cause.kind, "invalid_request");
  assert.equal(switched.pi.writes.some((f) => f.type === "set_thinking_level"), false);

  // Partial set_model reply (omitting provider and reasoning) falls back to catalog metadata.
  const partialReply = await synth(
    (frame, p) => {
      if (frame.type === "get_available_models") return p.ok(frame, { models: [restricted, nonReasoning] });
      if (frame.type === "set_model") return p.ok(frame, { id: "claude-wide", thinkingLevelMap: { minimal: null, max: "max" } });
      if (frame.type === "set_thinking_level") return p.ok(frame, {});
    },
    { state: idleState({ model: nonReasoning, thinkingLevel: "off" }) },
    { model: "anthropic/claude-wide", effort: "max" },
  );
  assert.equal(partialReply.res.ok, true, JSON.stringify(partialReply.res));
  assert.deepEqual(
    partialReply.pi.writes.filter((f) => f.type === "set_thinking_level").map((f) => f.level),
    ["max"],
  );
});

test("extension dialogs emit permission/question frames and cancel on run end if unanswered; notify is shown as a delta", async () => {
  let acks = 0;
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      acks += 1;
      startRun(frame, p);
      p.push({ type: "extension_ui_request", id: "ui-1", method: "confirm", title: "Allow bash?", message: "rm -rf" });
      p.push({ type: "extension_ui_request", id: "ui-2", method: "select", title: "Pick", options: ["a"] });
      p.push({ type: "extension_ui_request", id: "ui-3", method: "notify", message: "hello", notifyType: "info" });
      p.push({ type: "extension_ui_request", id: "ui-4", method: "setStatus", statusKey: "k", statusText: "t" });
      endRun(p);
    }
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "completed");
  assert.equal(acks, 1);
  const perm = h.all.find((f) => f.type === "permission" && f.sendId === id);
  const quest = h.all.find((f) => f.type === "question" && f.sendId === id);
  assert.equal(perm?.tool, "bash");
  assert.equal(quest?.tool, "extension_ui_select");
  assert.deepEqual(
    pi.writes.filter((f) => f.type === "extension_ui_response"),
    [
      { type: "extension_ui_response", id: "ui-1", cancelled: true },
      { type: "extension_ui_response", id: "ui-2", cancelled: true },
    ],
  );
  const notices = h.all.filter((f) => f.type === "delta" && f.update.type === "extension_ui_request");
  assert.deepEqual(notices.map((f) => f.update.method), ["notify"]);
});

test("a prompt answered without an id still settles its request (Pi's reply is matched to the oldest prompt)", async () => {
  const { h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      p.push({ type: "response", command: "prompt", success: true, data: { disposition: "started" } });
      p.push({ type: "agent_start" });
      endRun(p);
    }
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  assert.equal((await h.until((f) => f.type === "runDone" && f.sendId === id)).result.reason, "completed");
});

test("a prompt Pi refuses fails the send, starts no run, and leaves the session usable", async () => {
  let refuse = true;
  const { h } = await synth((frame, p) => {
    if (frame.type !== "prompt") return;
    if (refuse) return p.fail(frame, "Agent is compacting");
    startRun(frame, p);
    endRun(p);
  });
  const bad = await h.request({ type: "send", sessionId: "s", message: "go" });
  assert.equal(bad.ok, false);
  assert.match(bad.error.cause.message, /Agent is compacting/);
  assert.ok(!h.all.some((f) => f.type === "runDone"));
  refuse = false;
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  assert.equal((await h.until((f) => f.type === "runDone" && f.sendId === id)).result.reason, "completed");
});

test("a model error ends the run failed with the engine's message and kind; a later successful auto-retry clears it", async () => {
  const errored = { role: "assistant", content: [], stopReason: "error", errorMessage: "429 rate limit exceeded", usage: { input: 3, output: 0 } };
  let mode = "fail";
  const { h } = await synth((frame, p) => {
    if (frame.type !== "prompt") return;
    startRun(frame, p);
    if (mode === "fail") return endRun(p, errored);
    p.push({ type: "message_end", message: errored });
    p.push({ type: "auto_retry_start", attempt: 1, maxAttempts: 2, delayMs: 10, errorMessage: "429" });
    p.push({ type: "auto_retry_end", success: true, attempt: 1 });
    endRun(p);
  });
  const a = h.nextId();
  h.send({ id: a, type: "send", sessionId: "s", message: "go" });
  const failed = await h.until((f) => f.type === "runDone" && f.sendId === a);
  assert.equal(failed.ok, false);
  assert.equal(failed.result.reason, "failed");
  assert.equal(failed.error.cause.kind, "rate_limit");
  assert.deepEqual(failed.result.retry, { why: "rate_limit" });
  assert.equal(failed.error.cause.message, "429 rate limit exceeded");
  mode = "retry";
  const b = h.nextId();
  h.send({ id: b, type: "send", sessionId: "s", message: "go" });
  const recovered = await h.until((f) => f.type === "runDone" && f.sendId === b);
  assert.equal(recovered.ok, true);
  assert.equal(recovered.result.reason, "completed");
});

test("Pi aborting on its own ends the run cancelled; a handled extension command ends it without any agent run", async () => {
  let n = 0;
  const { h } = await synth((frame, p) => {
    if (frame.type !== "prompt") return;
    n += 1;
    if (n === 1) {
      startRun(frame, p);
      p.push({ type: "agent_settled", aborted: true });
    } else p.ok(frame, { disposition: "handled" });
  });
  const a = h.nextId();
  h.send({ id: a, type: "send", sessionId: "s", message: "go" });
  assert.equal((await h.until((f) => f.type === "runDone" && f.sendId === a)).result.reason, "cancelled");
  const b = h.nextId();
  h.send({ id: b, type: "send", sessionId: "s", message: "/some-extension-command" });
  const handled = await h.until((f) => f.type === "runDone" && f.sendId === b);
  assert.equal(handled.result.reason, "completed");
});

test("the run stays open while Pi says it is still busy after agent_settled", async () => {
  let probes = 0;
  const { h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "agent_settled" });
      }
    },
    { state: () => (++probes === 1 ? idleState({ isStreaming: true }) : idleState()) },
  );
  // probe 1 is open's own get_state (idle); the settle probes after it are 2, 3...
  probes = 0;
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  await settleMs(60);
  assert.ok(!h.all.some((f) => f.type === "runDone" && f.sendId === id), "busy: not done yet");
});

test("a Pi that sends agent_end but never agent_settled (real 0.73.1) still ends the run, after the idle probe", async () => {
  const { h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "agent_end", messages: [] });
      }
    },
    {},
    {},
    { settleFallbackMs: 20 },
  );
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "completed");
});

test("agent_end followed by more agent work (agent_start) does not end the run early", async () => {
  const { h, pi } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "agent_end", messages: [] });
      }
    },
    {},
    {},
    { settleFallbackMs: 60 },
  );
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  await settleMs(20);
  pi.push({ type: "agent_start" });
  await settleMs(120);
  assert.ok(!h.all.some((f) => f.type === "runDone" && f.sendId === id), "a new agent_start cancels the pending settle");
});

test("Pi starting agent work on its own, outside a run, stops the session", async () => {
  const { pi, h } = await synth(() => {});
  pi.push({ type: "agent_start" });
  await settleMs();
  assert.equal(pi.closed, true);
  const res = await h.request({ type: "send", sessionId: "s", message: "go" });
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "session_lost");
});

test("Pi dying mid-run ends the run once as failed with a broken thread", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") startRun(frame, p);
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  await h.until((f) => f.type === "delta" && f.sendId === id);
  pi.die();
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  await settleMs();
  assert.equal(h.all.filter((f) => f.type === "runDone" && f.sendId === id).length, 1);
  assert.equal(done.ok, false);
  assert.equal(done.result.reason, "failed");
  assert.equal(done.result.threadDisposition, "broken");
});

test("a Pi that never answers the idle probe fails the run and is stopped", async () => {
  let probes = 0;
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "agent_settled" });
      }
    },
    { state: () => idleState() },
    {},
    { probeTimeoutMs: 20 },
  );
  // From now on get_state is never answered.
  const original = pi.write.bind(pi);
  pi.write = (text) => {
    const frame = JSON.parse(text);
    if (frame.type === "get_state") return void (probes += 1) || true;
    return original(text);
  };
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "failed");
  assert.equal(done.result.threadDisposition, "broken");
  assert.equal(probes, 3);
  assert.equal(pi.closed, true);
});

test("cancel falls back after the grace if Pi never settles, and closeSession stops the process", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") startRun(frame, p);
    if (frame.type === "clear_queue") p.ok(frame, { steering: [], followUp: [] });
    if (frame.type === "abort") p.ok(frame);
  }, {}, {}, { cancelGraceMs: 30 });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  await h.until((f) => f.type === "delta" && f.sendId === id);
  const cancel = h.request({ type: "cancel", sendId: id });
  assert.deepEqual((await cancel).result, { cancelled: true });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "cancelled");
  await h.request({ type: "closeSession", sessionId: "s" });
  assert.equal(pi.closed, true);
});

test("cancelling a compaction stops Pi and marks the thread broken so the core reopens it", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "compact") p.push({ type: "compaction_start", reason: "manual" });
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "/compact" });
  await h.until((f) => f.type === "delta" && f.update.type === "compaction_start");
  assert.deepEqual((await h.request({ type: "cancel", sendId: id })).result, { cancelled: true });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "cancelled");
  assert.equal(done.result.threadDisposition, "broken");
  assert.equal(pi.closed, true);
});

test("a rollback Pi's extension cancels is reported not ok and changes nothing", async () => {
  const { h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        endRun(p);
      }
      if (frame.type === "fork") p.ok(frame, { cancelled: true });
    },
    { entries: { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" } },
  );
  // opened on a session with two earlier user messages: each counts as a turn
  const rolled = await h.request({ type: "rollback", sessionId: "s", toTurn: "u1" });
  assert.deepEqual(rolled.result, { ok: false });
});

test("rebuilt turns follow the active branch only: a user message on an abandoned branch is not a turn", async () => {
  const entries = { entries: [user("u1", null), user("old", "u1"), user("u2", "u1"), user("u3", "u2")], leafId: "u3" };
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "fork") p.ok(frame, { cancelled: false });
    },
    { entries },
  );
  const rolled = await h.request({ type: "rollback", sessionId: "s", toTurn: "u1" });
  assert.equal(rolled.ok, true, JSON.stringify(rolled));
  assert.deepEqual(pi.writes.filter((f) => f.type === "fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: "u2" }]);
});

test("rollback with beforeTurn verifies the turn, forks before it, updates engineSessionId/leaf/turns, and rejects unknown or conflicting turns", async () => {
  const initialEntries = { entries: [user("u1", null), user("u2", "u1"), user("u3", "u2")], leafId: "u3" };
  const rolledEntries = { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" };
  let step = 0;
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "fork") {
        step += 1;
        p.ok(frame, { cancelled: false });
      }
    },
    {
      state: () => idleState({ sessionFile: step === 0 ? "/s/1.jsonl" : "/s/2.jsonl" }),
      entries: initialEntries,
    },
  );
  // Swap get_entries behavior after fork so the rebuilt branch has only u1, u2.
  const origWrite = pi.write.bind(pi);
  pi.write = (text) => {
    for (const line of text.split("\n")) {
      if (!line.trim()) continue;
      const frame = JSON.parse(line);
      if (frame.type === "get_entries" && step > 0) {
        pi.writes.push(frame);
        pi.ok(frame, rolledEntries);
        return true;
      }
    }
    return origWrite(text);
  };
  const unknown = await h.request({ type: "rollback", sessionId: "s", beforeTurn: "missing" });
  assert.equal(unknown.ok, false);
  assert.equal(unknown.error.cause.kind, "invalid_request");
  const both = await h.request({ type: "rollback", sessionId: "s", toTurn: "u1", beforeTurn: "u2" });
  assert.equal(both.ok, false);
  assert.equal(both.error.cause.kind, "invalid_request");

  const rolled = await h.request({ type: "rollback", sessionId: "s", beforeTurn: "u3" });
  assert.equal(rolled.ok, true, JSON.stringify(rolled));
  assert.deepEqual(rolled.result, { ok: true, engineSessionId: "/s/2.jsonl" });
  assert.deepEqual(pi.writes.filter((f) => f.type === "fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: "u3" }]);

  // u3 was dropped from session.turns so rolling back before u3 again fails UnknownTurn, while u2 is still known.
  const dropped = await h.request({ type: "rollback", sessionId: "s", beforeTurn: "u3" });
  assert.equal(dropped.ok, false);
  assert.equal(dropped.error.cause.name, "UnknownTurn");
  const again = await h.request({ type: "rollback", sessionId: "s", beforeTurn: "u2" });
  assert.equal(again.ok, true, JSON.stringify(again));
  assert.deepEqual(pi.writes.filter((f) => f.type === "fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: "u3" }, { type: "fork", entryId: "u2" }]);
});

test("thread_rollback with beforeTurn: rolling back before the second turn matches rolling back to the first", async () => {
  const ctx = await ready("thread_rollback");
  const original = await open(ctx);
  const [p1, p2, p3] = ctx.replay.promptTexts();
  await run(ctx, p1);
  const b = await run(ctx, p2);
  const rolled = await ctx.h.request({ type: "rollback", sessionId: "s", beforeTurn: b.turnId });
  assert.equal(rolled.ok, true, JSON.stringify(rolled));
  assert.notEqual(rolled.result.engineSessionId, original);
  assert.equal(rolled.result.engineSessionId, "/pi-sessions/session-2.jsonl");
  assert.deepEqual(ctx.replay.commands("fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: b.turnId }]);
  const c = await run(ctx, p3);
  assert.equal(c.done.result.reason, "completed");
  expectClean(ctx.replay);
});

test("resume fails with session_lost when Pi opens another file; fork and unknown requests are unsupported", async () => {
  const pi = piFor(() => {}, { state: idleState({ sessionFile: "/s/other.jsonl" }) });
  const h = boot({ spawn: () => pi });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const resumed = await h.request({ type: "open", operation: "resume", engineSessionId: "/s/1.jsonl", sessionId: "s", cwd: "/work", options: {} });
  assert.equal(resumed.ok, false);
  assert.equal(resumed.error.cause.kind, "session_lost");
  const forked = await h.request({ type: "open", operation: "fork", sessionId: "t", cwd: "/work", options: {} });
  assert.equal(forked.error.cause.kind, "unsupported");
  const noId = await h.request({ type: "open", operation: "resume", sessionId: "t", cwd: "/work", options: {} });
  assert.equal(noId.error.cause.kind, "invalid_request");

  const ok = await synth(() => {});
  const bad = await ok.h.request({ type: "send", sessionId: "s", message: { nope: 1 } });
  assert.equal(bad.error.cause.kind, "invalid_request");
  const unknown = await ok.h.request({ type: "stopTask", sessionId: "s", taskId: "t" });
  assert.equal(unknown.error.cause.name, "UnsupportedRequest");
});

test("respond to a request id the host never asked is ignored", async () => {
  const { h } = await synth(() => {});
  const res = await h.request({ type: "respond", requestId: "p-1", decision: { behavior: "allow" } });
  assert.equal(res.ok, true);
  assert.equal(res.result, null);
});

test("a missing pi binary is PiNotFound", async () => {
  const pi = scriptedPi(() => {});
  const h = boot({
    spawn: () => {
      queueMicrotask(() => pi.pending && 0);
      return Object.assign(pi, { exited: Promise.resolve({ code: null, signal: null, error: Object.assign(new Error("spawn pi ENOENT"), { code: "ENOENT" }) }) });
    },
  });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options: {} });
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.name, "PiNotFound");
});

