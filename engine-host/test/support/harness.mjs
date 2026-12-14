import { createInterface } from "node:readline";
import { PassThrough } from "node:stream";
import { runHost } from "../../src/host.mjs";

/**
 * Boots `runHost` in-process over in-memory streams for a given family.
 *
 * `next(pred)` consumes (splices) the first matching frame from `frames`;
 * `until(pred)` resolves with the first matching frame in `all` without removing it.
 * Both hold a ref'd timer while waiting so Node's test runner reports a timeout
 * instead of draining the event loop when a frame depends on an unref'd host timer.
 */
export function bootHost(family, { timeoutMs = 60_000 } = {}) {
  const input = new PassThrough();
  const output = new PassThrough();
  const all = [];
  const frames = [];
  const waiters = [];

  createInterface({ input: output }).on("line", (line) => {
    const frame = JSON.parse(line);
    all.push(frame);
    frames.push(frame);
    for (const waiter of [...waiters]) waiter();
  });

  runHost({ family, input, output });

  function wait(find, ms) {
    return new Promise((resolve, reject) => {
      let deadline = null;
      function stop() {
        if (deadline !== null) {
          clearTimeout(deadline);
          deadline = null;
        }
        const at = waiters.indexOf(check);
        if (at >= 0) waiters.splice(at, 1);
      }
      function check() {
        const found = find();
        if (found === undefined) return false;
        stop();
        resolve(found);
        return true;
      }
      if (!check()) {
        deadline = setTimeout(() => {
          stop();
          reject(new Error(`timed out after ${ms}ms waiting for expected frame`));
        }, ms);
        waiters.push(check);
      }
    });
  }

  const next = (pred, ms = timeoutMs) =>
    wait(() => {
      const i = frames.findIndex(pred);
      return i < 0 ? undefined : frames.splice(i, 1)[0];
    }, ms);

  const until = (pred, ms = timeoutMs) => wait(() => all.find(pred), ms);

  const send = (frame) => input.write(`${JSON.stringify(frame)}\n`);

  let id = 1;
  const nextId = () => ++id;

  const request = async (frame) => {
    const n = ++id;
    send({ id: n, ...frame });
    return until((f) => f.type === "response" && f.id === n);
  };

  const call = async (type, fields = {}) => {
    const myId = ++id;
    send({ id: myId, type, ...fields });
    return { id: myId, response: await next((f) => f.type === "response" && f.id === myId) };
  };

  const close = () => input.end();

  return { input, output, all, frames, next, until, send, request, call, nextId, close };
}

export async function handshake(h) {
  await h.next((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  return h.next((f) => f.id === 1);
}

export const settle = (ms = 30) => new Promise((r) => setTimeout(r, ms));
