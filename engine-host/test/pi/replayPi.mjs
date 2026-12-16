import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { AsyncQueue } from "../../src/asyncQueue.mjs";

// Replays a T3 Code pi_transcript (recorded Pi 1.0.0 `--mode rpc` sessions; MIT, Copyright (c) 2026 T3 Tools Inc., commit
// 9168ca73d02003557725430b515b44e1551544af; see test/fixtures/NOTICE) as a fake Pi process behind the family's `spawn`.
// Entries: `expect_outbound` is a command the family writes to Pi, `emit_inbound` is a line Pi writes back, `process_start@pN`
// opens the N-th process of the recording.
//
// How a command is matched, and what the replay tolerates (this host is not T3's adapter, so the wire is not identical):
// - A command is matched to the next recorded command of the same type; recorded commands the host never sends (T3's
//   `get_session_stats`, `set_session_name`, the `get_state` before every prompt) are skipped together with their replies.
//   A skip may never cross a prompt, abort, clear_queue, compact or fork: those must arrive in the recorded order.
// - Every field except `id` must equal the recording (prompt text and `streamingBehavior`, `get_entries.since`, `fork.entryId`,
//   `compact.customInstructions`, `set_model`); a difference is recorded in `failures`.
// - A read the recording never made at that point (`get_state`, `get_entries`, `get_available_models`, `get_messages`) is
//   answered with the most recent recorded reply to the same command, and counted in `fallbacks`. Anything else unrecorded is
//   refused and counted in `unmatched`; a complete test leaves both lists as it expects.
// - Reply ids are replaced with the host's own (T3 used `t3-N`; recorded `prompt` and `compact` replies carry none, which
//   Pi echoes in life, so the replay adds the host's id).
// - T3's launch: `--extension <any>` (its own injected extension) is not sent, and `--approve` is not sent (the host refuses
//   it), so the replay compares the arguments without those two.
// - T3 sends `set_model` after every start even when Pi already reports that model; the host sends it only when the live model
//   differs, so a recorded `set_model` is skipped like the other bookkeeping.
const SIGNIFICANT = new Set(["prompt", "abort", "clear_queue", "compact", "fork", "new_session", "switch_session"]);
const READS = new Set(["get_state", "get_entries", "get_available_models", "get_messages", "get_session_stats"]);

const processOf = (label) => {
  const match = /@p(\d+)$/.exec(label ?? "");
  return match ? Number(match[1]) : 1;
};

const withoutId = ({ id: _id, ...rest }) => rest;

/** The `pi` arguments a recording started with, minus what the host never sends (see above). */
export function recordedArgs(source, processIndex = 1) {
  const entries = Array.isArray(source) ? source : readFileSync(source, "utf8").trim().split("\n").map((l) => JSON.parse(l));
  const start = entries.find((e) => e.type === "expect_outbound" && e.frame?.type === "process_start" && processOf(e.label) === processIndex);
  assert.ok(start, `process ${processIndex} in the recording`);
  const args = start.frame.args.filter((a) => a !== "--approve");
  const at = args.indexOf("--extension");
  if (at >= 0) args.splice(at, 2);
  return args;
}

/** The launch arguments the host adds after `--mode rpc [--session <file>]`: pass these as `options.args`. */
export function extraArgs(source, processIndex = 1) {
  const args = recordedArgs(source, processIndex);
  const at = args.indexOf("--session");
  return args.slice(at >= 0 ? at + 2 : 2);
}

export function replayPi(source) {
  const entries = Array.isArray(source) ? source : readFileSync(source, "utf8").trim().split("\n").map((l) => JSON.parse(l));
  assert.equal(entries[0].type, "transcript_start");
  assert.equal(entries[0].provider, "pi");
  const groups = new Map();
  for (const entry of entries.slice(1)) {
    const n = processOf(entry.label);
    if (!groups.has(n)) groups.set(n, []);
    groups.get(n).push(entry);
  }
  const spawns = [];
  const procs = [];
  const failures = [];
  const unmatched = [];
  const fallbacks = [];
  const writes = []; // every command the host wrote, in order, with its process number
  const uiResponses = [];

  const spawn = (options) => {
    const n = spawns.length + 1;
    spawns.push(options);
    const body = groups.get(n);
    assert.ok(body, `the recording has a process ${n}`);
    const start = body[0];
    assert.equal(start.frame.type, "process_start");
    assert.deepEqual(options.args, recordedArgs(entries, n), `pi arguments of process ${n}`);
    const incoming = new AsyncQueue();
    let cursor = 1;
    let exitOk;
    const exited = new Promise((resolve) => (exitOk = resolve));
    const proc = { number: n, closed: false };

    const lastReply = (type) => {
      const replies = body.filter((e) => e.type === "emit_inbound" && e.frame?.type === "response" && e.frame.command === type);
      return replies.findLast((e) => body.indexOf(e) < cursor) ?? replies.at(-1);
    };
    const reply = (frame, id) => incoming.push(`${JSON.stringify(frame.type === "response" && frame.command ? { ...frame, id } : frame)}\n`);

    const command = (frame) => {
      writes.push({ process: n, frame });
      if (frame.type === "extension_ui_response") return void uiResponses.push(frame);
      const type = frame.type;
      let index = -1;
      for (let i = cursor; i < body.length; i += 1) {
        const e = body[i];
        if (e.type !== "expect_outbound") continue;
        if (e.frame.type === type) {
          index = i;
          break;
        }
        if (SIGNIFICANT.has(e.frame.type)) break;
      }
      if (index >= 0) {
        try {
          assert.deepEqual(withoutId(frame), withoutId(body[index].frame), `${type} (${body[index].label})`);
        } catch (cause) {
          failures.push(cause.message);
        }
        cursor = index + 1;
        for (; cursor < body.length && body[cursor].type === "emit_inbound"; cursor += 1) reply(body[cursor].frame, frame.id);
        return;
      }
      if (READS.has(type) && lastReply(type)) {
        fallbacks.push(type);
        return reply(lastReply(type).frame, frame.id);
      }
      unmatched.push(type);
      reply({ type: "response", command: type, success: false, error: "replay: unrecorded command" }, frame.id);
    };

    Object.assign(proc, {
      stdout: incoming,
      exited,
      write(text) {
        for (const line of text.split("\n")) if (line.trim()) command(JSON.parse(line));
        return true;
      },
      async kill() {
        proc.closed = true;
        incoming.close();
        exitOk({ code: 0, signal: null });
        return exited;
      },
      /** Pi dies on its own. */
      die(code = 1) {
        incoming.close();
        exitOk({ code, signal: null });
      },
      /** One more line from Pi, for scenarios the recordings do not hold. */
      inject: (frame) => incoming.push(`${typeof frame === "string" ? frame : JSON.stringify(frame)}\n`),
      /** Recorded commands the host never wrote (a complete test leaves none that matter). */
      remaining: () => body.slice(cursor).filter((e) => e.type === "expect_outbound" && SIGNIFICANT.has(e.frame.type)).map((e) => e.label),
    });
    procs.push(proc);
    return proc;
  };

  return {
    spawn,
    spawns,
    procs,
    failures,
    unmatched,
    fallbacks,
    uiResponses,
    /** The commands the host wrote, optionally of one type, in order. */
    commands: (type) => writes.filter((w) => type === undefined || w.frame.type === type).map((w) => w.frame),
    /** Significant recorded commands never written, over every process. */
    remaining: () => procs.flatMap((p) => p.remaining()),
    /** The recorded prompt texts, in order. */
    promptTexts: () => entries.filter((e) => e.type === "expect_outbound" && e.frame?.type === "prompt").map((e) => e.frame.message),
  };
}
