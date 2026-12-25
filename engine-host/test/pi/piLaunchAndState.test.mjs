import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { checkLaunchArgs, parseCompactCommand, piLaunch, recordFramer, resolveModelSlug } from "../../src/families/pi.mjs";
import { replayPi } from "./replayPi.mjs";
import { settle as settleMs } from "../support/harness.mjs";
import { boot, endRun, fixture, idleState, MODEL_STATE, open, piFor, ready, recordedInventory, run, scriptedPi, startRun, synth, user } from "./piHelpers.mjs";

// ---- launch --------------------------------------------------------------------------------------------------------------

test("launch: --mode rpc first, a resumed file next, then the core's arguments; the confinement prefix and environment apply", async () => {
  const seen = [];
  const pi = piFor(() => {});
  const h = boot({ spawn: (options) => (seen.push(options), pi) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({
    type: "open",
    operation: "resume",
    engineSessionId: "/s/1.jsonl",
    sessionId: "s",
    cwd: "/work",
    options: { piPath: "/opt/pi", args: ["--provider", "openrouter", "--model", "m", "--no-extensions", "--thinking=high"] },
    confinement: { argvPrefix: ["sandbox-exec", "-p", "profile"], env: { PATH: "/bin", OPENROUTER_API_KEY: "from-core" }, cwd: "/jail" },
  });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.equal(seen[0].command, "sandbox-exec");
  assert.deepEqual(seen[0].args, ["-p", "profile", "/opt/pi", "--mode", "rpc", "--session", "/s/1.jsonl", "--provider", "openrouter", "--model", "m", "--no-extensions", "--thinking", "high"]);
  assert.deepEqual(seen[0].env, { PATH: "/bin", OPENROUTER_API_KEY: "from-core" });
  assert.equal(seen[0].cwd, "/jail");
});

test("launch arguments the host owns are refused: mode, session, extension-free approval, secrets in argv, positional prompts", () => {
  for (const args of [["--mode", "json"], ["--session", "x"], ["--session=x"], ["--no-session"], ["--approve"], ["-a"], ["--api-key", "k"], ["--api-key=k"], ["--print"], ["-p"], ["--continue"], ["--fork"], ["--resume"], ["--", "hello"], ["hello"], ["--provider", "p"], ["--model"], ["-z"]]) {
    assert.throws(() => checkLaunchArgs(args), (e) => e.kind === "invalid_request", JSON.stringify(args));
  }
  assert.throws(() => checkLaunchArgs("--model x"), (e) => e.kind === "invalid_request");
  assert.deepEqual(checkLaunchArgs(undefined), []);
  assert.deepEqual(checkLaunchArgs(["--provider", "p", "--model", "m", "--offline", "--ext-flag", "v", "--bare=1"]), ["--provider", "p", "--model", "m", "--offline", "--ext-flag", "v", "--bare=1"]);
});

// ---- models --------------------------------------------------------------------------------------------------------------

async function listModels(inventory, request = {}, state = idleState()) {
  const seen = [];
  const pi = scriptedPi((frame, p) => {
    if (frame.type === "get_state") return p.ok(frame, state);
    if (frame.type === "get_available_models") return typeof inventory === "function" ? inventory(frame, p) : p.ok(frame, inventory);
  });
  const h = boot({ spawn: (options) => (seen.push(options), pi) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "models", ...request });
  return { res, pi, seen, h };
}

test("models: a throwaway Pi lists what it reports, with the thinking levels the model's map allows, then is stopped", async () => {
  const { res, pi, seen } = await listModels(recordedInventory());
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, {
    models: [
      {
        id: "openrouter/deepseek/deepseek-v4-flash",
        name: "DeepSeek: DeepSeek V4 Flash 0423",
        provider: "openrouter",
        isDefault: true,
        efforts: [
          { id: "off", label: "Off" },
          { id: "high", label: "High", isDefault: true },
          { id: "xhigh", label: "Extra High" },
        ],
        defaultEffort: "high",
        contextWindow: 1048576,
        inputModalities: ["text"],
      },
    ],
  });
  assert.deepEqual(pi.writes.map((f) => f.type), ["get_state", "get_available_models"]);
  assert.deepEqual(seen[0].args, ["--mode", "rpc", "--no-session", "--offline"], "no session file, no network of its own");
  assert.equal(pi.closed, true, "the process does not outlive the request");
});

test("models: the core's launch arguments, working folder, prefix and environment apply; the host's own flags stay refused", async () => {
  const { res, seen } = await listModels(
    { models: [] },
    {
      cwd: "/work",
      piPath: "/opt/pi",
      options: { env: { PLAIN_SETTING: "pi-models-plain", OPENROUTER_API_KEY: "sk-pi-models-9999" } },
      args: ["--no-extensions", "--offline"],
      confinement: { argvPrefix: ["sandbox-exec", "-p", "profile"], env: { PATH: "/bin" }, cwd: "/jail" },
    },
  );
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, { models: [] });
  assert.equal(seen[0].command, "sandbox-exec");
  assert.deepEqual(seen[0].args, ["-p", "profile", "/opt/pi", "--mode", "rpc", "--no-session", "--no-extensions", "--offline"], "--offline is not added twice");
  assert.equal(seen[0].env.PLAIN_SETTING, "pi-models-plain");
  assert.equal(seen[0].env.OPENROUTER_API_KEY, "sk-pi-models-9999");
  assert.equal(seen[0].env.PATH, "/bin");
  assert.equal(seen[0].cwd, "/jail");
  const refused = await listModels({ models: [] }, { args: ["--session", "x"] });
  assert.equal(refused.res.ok, false);
  assert.equal(refused.res.error.cause.kind, "invalid_request");
  assert.equal(refused.seen.length, 0, "nothing is started for a refused argument");
});

test("models: no reasoning, no levels; xhigh and max need the model's own opt-in; a level the map nulls is gone; the active model's level is the default", async () => {
  const { res } = await listModels(
    {
      models: [
        { provider: "a", id: "plain", name: "Plain", reasoning: false },
        { provider: "a", id: "plain", name: "Duplicate", reasoning: false },
        { provider: "b", id: "thinker", reasoning: true },
        { provider: "b", id: "wide", name: "Wide", reasoning: true, thinkingLevelMap: { minimal: null, max: "max", xhigh: null } },
      ],
    },
    {},
    idleState({ model: { provider: "b", id: "wide" }, thinkingLevel: "medium" }),
  );
  assert.equal(res.ok, true, JSON.stringify(res));
  const [plain, thinker, wide] = res.result.models;
  assert.equal(res.result.models.length, 3, "a repeated provider and id is listed once");
  assert.deepEqual(plain, { id: "a/plain", name: "Plain", provider: "a", isDefault: false, efforts: [] });
  assert.equal(thinker.name, "b/thinker", "a model without a name is shown by its id");
  assert.deepEqual(thinker.efforts.map((e) => e.id), ["off", "minimal", "low", "medium", "high"]);
  assert.equal(thinker.defaultEffort, undefined, "only the active model has a known level");
  assert.deepEqual(wide.efforts.map((e) => e.id), ["off", "low", "medium", "high", "max"]);
  assert.equal(wide.defaultEffort, "medium");
});

test("models: an inventory without a list, or a model without an identity, is a failed request and the process is still stopped", async () => {
  for (const inventory of [{}, { models: [{ provider: "a" }] }, { models: [{ provider: " ", id: "x" }] }]) {
    const { res, pi } = await listModels(inventory);
    assert.equal(res.ok, false, JSON.stringify(inventory));
    assert.equal(res.error.cause.name, "PiRpcError");
    assert.equal(pi.closed, true);
  }
  const refused = await listModels((frame, p) => p.fail(frame, "Not logged in"));
  assert.equal(refused.res.ok, false);
  assert.equal(refused.res.error.cause.kind, "auth");
  assert.equal(refused.pi.closed, true);
});

test("models: what real Pi 0.73.1 answered with no credentials is an empty list, not an error", async () => {
  // Recorded 2026-12-05 from `pi --mode rpc --no-session --offline` (0.73.1; 1.8.0 answers the same) with an empty PI_CODING_AGENT_DIR: an "unknown" placeholder model.
  const state = {
    model: { id: "unknown", name: "unknown", api: "unknown", provider: "unknown", baseUrl: "", reasoning: false, input: [], cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 0, maxTokens: 0 },
    thinkingLevel: "off",
    isStreaming: false,
    isCompacting: false,
    steeringMode: "one-at-a-time",
    followUpMode: "one-at-a-time",
    sessionId: "01a24532-231d-762c-837c-f78b1ac18c53",
    autoCompactionEnabled: true,
    messageCount: 0,
    pendingMessageCount: 0,
  };
  const { res, pi } = await listModels({ models: [] }, {}, state);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, { models: [] });
  assert.equal(pi.closed, true);
});

test("open: a Pi that does not know get_entries (real 0.73.1 answers without an id) is refused as too old and stopped", async () => {
  const { res, pi } = await synth((frame, p) => (frame.type === "get_entries" ? p.failUnknown(frame) : undefined), { entries: null });
  assert.equal(res.ok, false, JSON.stringify(res));
  assert.equal(res.error.cause.name, "PiTooOld");
  assert.equal(res.error.cause.kind, "engine");
  assert.match(res.error.cause.message, /get_entries/);
  assert.equal(pi.closed, true);
});

test("readHistory: Pi 1.8.0's leading system message (role system, sections) goes back unchanged", async () => {
  const messages = [
    { role: "system", content: "", sections: { preamble: "You are a coding assistant running inside pi.", tools: "<tools>\n- read\n</tools>" } },
    { role: "user", content: [{ type: "text", text: "hi" }], timestamp: 1 },
  ];
  const { h } = await synth((frame, p) => (frame.type === "get_messages" ? p.ok(frame, { messages }) : undefined));
  const res = await h.request({ type: "readHistory", sessionId: "s" });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, messages);
});

test("a malformed confinement prefix is invalid_request", async () => {
  const h = boot({ spawn: () => assert.fail("not started") });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/w", options: {}, confinement: { argvPrefix: [] } });
  assert.equal(res.error.cause.kind, "invalid_request");
});

test("piLaunch: a .cmd runs under cmd.exe on Windows, elsewhere the binary is unchanged", () => {
  assert.deepEqual(piLaunch("pi", {}, { platform: "linux" }), { command: "pi", args: [] });
  const env = { PATH: "C:\\bin;D:\\tools", PATHEXT: ".EXE;.CMD", ComSpec: "C:\\Windows\\System32\\cmd.exe" };
  const exists = (p) => p === "D:\\tools\\pi.CMD";
  assert.deepEqual(piLaunch("pi", env, { platform: "win32", exists }), { command: "C:\\Windows\\System32\\cmd.exe", args: ["/d", "/c", "D:\\tools\\pi.CMD"] });
  assert.deepEqual(piLaunch("pi", env, { platform: "win32", exists: (p) => p === "C:\\bin\\pi.EXE" }), { command: "C:\\bin\\pi.EXE", args: [] });
});

test("/compact parsing follows T3: bare, with instructions, never a lookalike", () => {
  assert.deepEqual(parseCompactCommand("/compact"), {});
  assert.deepEqual(parseCompactCommand("  /compact  "), {});
  assert.deepEqual(parseCompactCommand("/compact keep the marker"), { customInstructions: "keep the marker" });
  assert.equal(parseCompactCommand("/compacting"), null);
  assert.equal(parseCompactCommand("please /compact"), null);
});

test("model slugs split through Pi's reported provider and id pairs, else at the first slash", () => {
  const reported = [{ provider: "openrouter/eu", id: "a/b" }];
  assert.deepEqual(resolveModelSlug("openrouter/eu/a/b", reported), { provider: "openrouter/eu", modelId: "a/b" });
  assert.deepEqual(resolveModelSlug("openrouter/eu/a/b", []), { provider: "openrouter", modelId: "eu/a/b" });
  assert.equal(resolveModelSlug("nodash", []), null);
  assert.equal(resolveModelSlug("/x", []), null);
  assert.equal(resolveModelSlug("x/", []), null);
});

test("records are LF-delimited with the trailing CR stripped; U+2028 stays inside a record; long and split lines are handled", () => {
  const frame = recordFramer();
  assert.deepEqual(frame('{"a":1}\r\n{"b":"x\u2028y"}\n{"c"').lines, ['{"a":1}', '{"b":"x\u2028y"}']);
  assert.deepEqual(frame(':3}\n').lines, ['{"c":3}']);
  assert.deepEqual(frame("\n\n").lines, []);
  const big = recordFramer();
  const out = big(`${"x".repeat(7 * 1024 * 1024 + 1)}\n{"ok":true}\n`);
  assert.equal(out.dropped, 1);
  assert.deepEqual(out.lines, ['{"ok":true}']);
});

test("non-JSON stdout lines are ignored", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      p.push("not json at all");
      p.push("[1,2]");
      startRun(frame, p);
      endRun(p);
    }
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  assert.equal((await h.until((f) => f.type === "runDone" && f.sendId === id)).result.reason, "completed");
  assert.ok(pi.writes.length > 0);
});

test("the host enables the pi family by default and disables it only on 0 or false", () => {
  const main = fileURLToPath(new URL("../../src/main.mjs", import.meta.url));
  const run = (flag) => {
    const env = { ...process.env };
    delete env.ORBYN_ENGINE_HOST_PI;
    if (flag !== undefined) env.ORBYN_ENGINE_HOST_PI = flag;
    return spawnSync(process.execPath, [main, "pi"], { input: "", encoding: "utf8", env });
  };
  for (const flag of ["0", "false"]) {
    const off = run(flag);
    assert.equal(off.status, 2, flag);
    assert.match(off.stderr, /unknown family: pi/, flag);
  }
  for (const flag of [undefined, "", "1"]) {
    const on = run(flag);
    assert.equal(on.status, 0);
    const hello = JSON.parse(on.stdout.split("\n")[0]);
    assert.equal(hello.family, "pi");
    assert.deepEqual(hello.capabilities, [
      "steer", "fork", "rollback", "models", "usage", "readHistory",
      "one_shot", "compact", "setRuntimeMode", "setServiceTier", "setPreparedCompaction", "setCompactionPointReporting",
    ]);
  }
});

// ---- readHistory: get_messages (no recording holds it; the reply shape is T3's readThreadSnapshot, the messages are recorded) ----

/** The user and assistant messages Pi announced in a recording, as Pi's `get_messages` returns them (`{messages}`). */
const recordedMessages = (name) =>
  readFileSync(fixture(name), "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
    .filter((e) => e.type === "emit_inbound" && e.frame?.type === "message_end" && ["user", "assistant"].includes(e.frame.message?.role))
    .map((e) => e.frame.message);

test("readHistory: Pi's get_messages reply comes back as its messages, unchanged and in order", async () => {
  const messages = recordedMessages("multi_turn");
  assert.ok(messages.length >= 4);
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "get_messages") p.ok(frame, { messages });
  });
  const res = await h.request({ type: "readHistory", sessionId: "s" });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, messages);
  assert.deepEqual(pi.writes.filter((f) => f.type === "get_messages").map(({ id, ...f }) => f), [{ type: "get_messages" }]);
});

test("readHistory: no message list is an engine error, a huge one HistoryTooLarge, an unknown session invalid_request", async () => {
  const { h } = await synth((frame, p) => {
    if (frame.type === "get_messages") p.ok(frame, {});
  });
  const empty = await h.request({ type: "readHistory", sessionId: "s" });
  assert.equal(empty.ok, false);
  assert.equal(empty.error.cause.kind, "engine");
  const unknown = await h.request({ type: "readHistory", sessionId: "nope" });
  assert.equal(unknown.error.cause.kind, "invalid_request");

  const big = await synth((frame, p) => {
    if (frame.type === "get_messages") p.ok(frame, { messages: [{ role: "user", content: [{ type: "text", text: "x".repeat(6.5 * 1024 * 1024) }] }] });
  });
  const tooLarge = await big.h.request({ type: "readHistory", sessionId: "s" });
  assert.equal(tooLarge.ok, false);
  assert.equal(tooLarge.error.cause.name, "HistoryTooLarge");
});

// ---- usage: get_session_stats (recorded in multi_turn, thread_rollback and pi_compaction) ---------------------------------------

/** The `get_session_stats` replies of a recording, as Pi sent them. */
const recordedStats = (name) =>
  readFileSync(fixture(name), "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
    .filter((e) => e.type === "emit_inbound" && e.frame?.type === "response" && e.frame.command === "get_session_stats")
    .map((e) => e.frame.data);

test("usage: the last finished run's total with Pi's own session counters, tokens, cost and context window, from the recorded get_session_stats", async () => {
  const ctx = await ready("multi_turn");
  await open(ctx);
  const first = await run(ctx, ctx.replay.promptTexts()[0]);
  const res = await ctx.h.request({ type: "usage", sessionId: "s" });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result.usage, first.done.result.usage, "the last run's total");
  assert.equal(res.result.limits, null, "Pi reports no rate-limit windows");
  const recorded = recordedStats("multi_turn").map(({ tokens, cost, contextUsage }) => ({ tokens, cost, contextUsage }));
  assert.ok(recorded.some((r) => JSON.stringify(r) === JSON.stringify(res.result.stats)), JSON.stringify(res.result.stats));
  assert.equal(res.result.stats.contextUsage.contextWindow, 1048576);
  assert.equal(typeof res.result.stats.tokens.total, "number");
  assert.equal(ctx.replay.commands("get_session_stats").length, 1);
});

test("usage: before any run usage is null; stats Pi cannot give are null; a lost Pi or an unknown session is refused", async () => {
  const stats = recordedStats("thread_rollback")[0];
  const { h } = await synth((frame, p) => {
    if (frame.type === "get_session_stats") p.ok(frame, stats);
  });
  const fresh = await h.request({ type: "usage", sessionId: "s" });
  assert.equal(fresh.result.usage, null);
  assert.deepEqual(fresh.result.stats, { tokens: stats.tokens, cost: stats.cost, contextUsage: stats.contextUsage });

  const old = await synth((frame, p) => {
    if (frame.type === "get_session_stats") p.fail(frame, "Unknown command: get_session_stats");
  });
  const none = await old.h.request({ type: "usage", sessionId: "s" });
  assert.equal(none.ok, true, JSON.stringify(none));
  assert.deepEqual(none.result, { usage: null, limits: null, stats: null });

  const odd = await synth((frame, p) => {
    if (frame.type === "get_session_stats") p.ok(frame, { tokens: "many", cost: null, contextUsage: [1] });
  });
  assert.deepEqual((await odd.h.request({ type: "usage", sessionId: "s" })).result.stats, null);

  const unknown = await h.request({ type: "usage", sessionId: "nope" });
  assert.equal(unknown.error.cause.kind, "invalid_request");
  const nothing = await h.request({ type: "usage" });
  assert.equal(nothing.error.cause.kind, "invalid_request");

  const dead = await synth(() => {});
  dead.pi.die();
  await settleMs();
  const lost = await dead.h.request({ type: "usage", sessionId: "s" });
  assert.equal(lost.ok, false);
  assert.equal(lost.error.cause.kind, "session_lost");
});

// ---- attachments: the prompt's `images` (T3 adapter.ts resolvePromptPayload; adapter.test.ts checks the `images` frame) ------------

const attachDir = mkdtempSync(join(tmpdir(), "pi-attach-"));
const attachFile = (name, bytes) => {
  const path = join(attachDir, name);
  writeFileSync(path, bytes);
  return path;
};
/** A Pi that starts and ends a run for each prompt. */
const promptingPi = () =>
  synth((frame, p) => {
    if (frame.type === "prompt") {
      startRun(frame, p);
      endRun(p);
    }
  });
const sendWith = async ({ pi, h }, message) => {
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message });
  const accepted = await h.until((f) => f.type === "response" && f.id === id);
  if (accepted.ok) await h.until((f) => f.type === "runDone" && f.sendId === id);
  return { accepted, prompts: pi.writes.filter((f) => f.type === "prompt").map(({ id: _id, ...f }) => f) };
};

test("attachments: an image goes to Pi as a base64 `images` entry and its path is listed in the prompt text, as T3 sends it", async () => {
  const path = attachFile("shot.png", Buffer.from([1, 2, 3]));
  const ctx = await promptingPi();
  const { accepted, prompts } = await sendWith(ctx, { text: "what is this?", attachments: [{ path, mimeType: "image/png" }] });
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  assert.deepEqual(prompts, [
    {
      type: "prompt",
      message: `what is this?\n\n[Attached image "shot.png" is saved at: ${path}]`,
      streamingBehavior: "steer",
      images: [{ type: "image", data: "AQID", mimeType: "image/png" }],
    },
  ]);
});

test("attachments: the type comes from the extension without a mime type; a name is used when given; a file or an unsupported image is listed by path only", async () => {
  const jpg = attachFile("a.JPG", Buffer.from([4]));
  const note = attachFile("notes.txt", "hello");
  const svg = attachFile("pic.svg", "<svg/>");
  const ctx = await promptingPi();
  const first = await sendWith(ctx, { text: "", attachments: [jpg, { path: note, name: "my notes" }, { path: svg, mimeType: "image/svg+xml" }] });
  assert.equal(first.accepted.ok, true, JSON.stringify(first.accepted));
  assert.deepEqual(first.prompts, [
    {
      type: "prompt",
      message: [`[Attached image "a.JPG" is saved at: ${jpg}]`, `[Attached file "my notes" is saved at: ${note}]`, `[Attached file "pic.svg" is saved at: ${svg}]`].join("\n\n"),
      streamingBehavior: "steer",
      images: [{ type: "image", data: "BA==", mimeType: "image/jpeg" }],
    },
  ]);
  const plain = await sendWith(ctx, { text: "no files", attachments: [] });
  assert.deepEqual(plain.prompts.at(-1), { type: "prompt", message: "no files", streamingBehavior: "steer" });
});

test("attachments: an unreadable path, a bad entry, a huge image, too many files and /compact with files are refused before any prompt, and the session still works", async () => {
  const big = attachFile("big.png", Buffer.alloc(10 * 1024 * 1024 + 1));
  const ok = attachFile("ok.png", Buffer.from([9]));
  const ctx = await promptingPi();
  const refused = async (attachments, text = "x") => {
    const { accepted, prompts } = await sendWith(ctx, { text, attachments });
    assert.equal(accepted.ok, false, JSON.stringify(attachments));
    assert.equal(accepted.error.cause.kind, "invalid_request");
    assert.equal(prompts.length, 0, "nothing reached Pi");
  };
  await refused([{ path: join(attachDir, "missing.png") }]);
  await refused([{ mimeType: "image/png" }]);
  await refused([42]);
  await refused("not a list");
  await refused([big]);
  await refused(Array.from({ length: 101 }, () => ok));
  await refused([ok], "/compact");
  const after = await sendWith(ctx, { text: "still fine", attachments: [ok] });
  assert.equal(after.accepted.ok, true, JSON.stringify(after.accepted));
  assert.equal(after.prompts.length, 1);
});

test("applySelection tolerates nullish get_state data during send with model override", async () => {
  let stateCalls = 0;
  let setModelSeen;
  const ctx = await synth(
    (frame, p) => {
      if (frame.type === "get_available_models") return p.ok(frame, { models: [{ provider: "openai", id: "gpt-5" }] });
      if (frame.type === "set_model") {
        setModelSeen = { provider: frame.provider, modelId: frame.modelId };
        return p.ok(frame, { provider: frame.provider, id: frame.modelId });
      }
      if (frame.type === "prompt") {
        startRun(frame, p);
        endRun(p);
      }
    },
    { state: () => (++stateCalls === 1 ? idleState() : null) },
  );
  const id = ctx.h.nextId();
  ctx.h.send({ id, type: "send", sessionId: "s", message: "hello", options: { model: "openai/gpt-5" } });
  const accepted = await ctx.h.until((f) => f.type === "response" && f.id === id);
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  await ctx.h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.deepEqual(setModelSeen, { provider: "openai", modelId: "gpt-5" });
});
