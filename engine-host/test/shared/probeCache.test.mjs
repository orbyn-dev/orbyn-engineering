import assert from "node:assert/strict";
import { test } from "node:test";
import { createGitRootResolver } from "../../src/families/cursor/helpers.mjs";
import { createLimitsReader } from "../../src/families/cursorReaders.mjs";
import { createTtlCache, digestValue } from "../../src/families/shared.mjs";

test("digestValue canonicalizes nested object keys and omits undefined properties", () => {
  assert.equal(digestValue({ b: 2, a: { y: 1, x: undefined, z: 3 } }), digestValue({ a: { z: 3, y: 1 }, b: 2, extra: undefined }));
  assert.notEqual(digestValue({ a: 1 }), digestValue({ a: 2 }));
});

test("createTtlCache: hit, TTL expiry, in-flight dedup, stale-write epoch guard, error non-caching, bounded eviction", async () => {
  let clock = 1000, calls = 0, release;
  const cache = createTtlCache({ ttlMs: 100, maxEntries: 2, now: () => clock });
  const p1 = cache.get("a", () => (++calls, new Promise((r) => (release = r))));
  const p2 = cache.get("a", () => (++calls, Promise.resolve("dup")));
  release("v1");
  assert.deepEqual(await Promise.all([p1, p2]), ["v1", "v1"]);
  assert.equal(calls, 1);
  assert.equal(await cache.get("a", () => (++calls, "v2")), "v1");
  clock = 1101;
  assert.equal(await cache.get("a", () => (++calls, "v2")), "v2");

  // Stale in-flight write after invalidate() / clear() / bypass must not poison entries.
  let finishStale;
  const stale = cache.get("k", () => new Promise((r) => (finishStale = r)));
  cache.invalidate("k");
  finishStale("stale");
  assert.equal(await stale, "stale");
  assert.equal(await cache.get("k", () => "fresh"), "fresh");

  let finishBypassed;
  const oldRun = cache.get("bk", () => new Promise((r) => (finishBypassed = r)));
  const bypassRun = cache.get("bk", () => "newer", { bypass: true });
  assert.equal(await bypassRun, "newer");
  finishBypassed("older");
  assert.equal(await oldRun, "older");
  assert.equal(await cache.get("bk", () => "miss"), "newer");

  await assert.rejects(cache.get("err", () => Promise.reject(new Error("transient"))), /transient/);
  assert.equal(await cache.get("err", () => "recovered"), "recovered");
  assert.equal(cache.size, 2);
});

test("cursor limits reader handles concurrent failing reads without TypeError, preserves checkedAt on hit, and expires cleanly", async () => {
  let clock = 10_000, limitCalls = 0, limitFail = true, releaseFetch;
  const readLimits = createLimitsReader({
    now: () => clock, ttlMs: 5000, env: { CURSOR_AUTH_TOKEN: "tok-cache" },
    fetch: () => {
      limitCalls += 1;
      if (limitFail) return new Promise((_, reject) => (releaseFetch = () => reject(new Error("down"))));
      return Promise.resolve({ ok: true, json: async () => ({ planUsage: { totalPercentUsed: 15 } }) });
    },
  });
  const f1 = readLimits();
  const f2 = readLimits();
  await new Promise((r) => setImmediate(r));
  releaseFetch();
  const [r1, r2] = await Promise.all([f1, f2]);
  assert.equal(r1.unavailable, "probeFailed");
  assert.equal(r2.unavailable, "probeFailed");
  assert.equal(limitCalls, 1, "concurrent failing callers shared in-flight request without TypeError");

  limitFail = false;
  const ok1 = await readLimits();
  assert.equal(ok1.windows[0].usedPercent, 15);
  clock += 1000;
  const ok2 = await readLimits();
  assert.equal(ok2.checkedAt, ok1.checkedAt, "cache hit preserves original checkedAt");
  assert.equal(limitCalls, 2);
  clock += 5001;
  assert.equal((await readLimits()).windows[0].usedPercent, 15);
  assert.equal(limitCalls, 3);
});

test("git rev-parse resolver caches per cwd, expires after TTL, and never caches errors", async () => {
  let clock = 1000, gitCalls = 0, gitFail = true;
  const resolveGitRoot = createGitRootResolver({
    ttlMs: 5000, now: () => clock,
    execFileImpl: async () => (++gitCalls, gitFail ? Promise.reject(new Error("timeout")) : { stdout: "/repo/root\n" }),
  });
  assert.equal(await resolveGitRoot("/repo/root/sub"), "/repo/root/sub");
  gitFail = false;
  assert.equal(await resolveGitRoot("/repo/root/sub"), "/repo/root");
  assert.equal(await resolveGitRoot("/repo/root/sub"), "/repo/root");
  assert.equal(gitCalls, 2);
  clock += 5001;
  assert.equal(await resolveGitRoot("/repo/root/sub"), "/repo/root");
  assert.equal(gitCalls, 3);
});
