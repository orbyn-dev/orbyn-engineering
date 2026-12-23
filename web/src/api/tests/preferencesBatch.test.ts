import { afterEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import { ApiFailure } from "../client";
import { queryPreferences, readPreferences, updatePreferences } from "../preferences";
import { resetSharedReadsForTests } from "../singleFlight";

const postedQueries = () =>
  vi.mocked(fetch).mock.calls
    .filter(([url, init]) => String(url) === "/api/settings/preferences/query" && (init?.method ?? "GET") === "POST")
    .map(([, init]) => JSON.parse(String(init?.body)) as { scope: unknown; keys?: string[] });

afterEach(() => {
  resetSharedReadsForTests();
  vi.unstubAllGlobals();
});

describe("queryPreferences microtask batching", () => {
  it("coalesces 3 concurrent same-scope queries into 1 POST and slices rows back in caller order", async () => {
    installMockFetch();
    const [first, second, third] = await Promise.all([
      queryPreferences({ scope: {}, keys: ["auto_pull", "automatic_git_fetch_minutes"] }),
      queryPreferences({ scope: {}, keys: ["enable_provider_update_checks", "auto_pull"] }),
      queryPreferences({ scope: {}, keys: ["default_thread_env_mode"] }),
    ]);

    const calls = postedQueries();
    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual({
      scope: {},
      keys: [
        "auto_pull",
        "automatic_git_fetch_minutes",
        "enable_provider_update_checks",
        "default_thread_env_mode",
      ],
    });

    expect(first.rows.map((row) => row.key)).toEqual(["auto_pull", "automatic_git_fetch_minutes"]);
    expect(second.rows.map((row) => row.key)).toEqual(["enable_provider_update_checks", "auto_pull"]);
    expect(third.rows.map((row) => row.key)).toEqual(["default_thread_env_mode"]);
    expect(first.catalog).toEqual(second.catalog);
    expect(second.catalog).toEqual(third.catalog);

    // Callers receive isolated copies so mutating one response cannot corrupt a sibling.
    first.rows[0]!.value = "mutated";
    expect(second.rows[1]!.value).not.toBe("mutated");
  });

  it("keeps different scopes separate while canonicalizing identical scopes with reordered keys", async () => {
    installMockFetch();
    const scopeA = { selection: { kind: "checkout", group_key: "mock:p-app", project_id: "p-app" } };
    const scopeASame = { selection: { project_id: "p-app", group_key: "mock:p-app", kind: "checkout" } };

    const [globalResult, checkoutFirst, checkoutSecond] = await Promise.all([
      queryPreferences({ scope: {}, keys: ["auto_pull"] }),
      queryPreferences({ scope: scopeA, keys: ["auto_pull"] }),
      queryPreferences({ scope: scopeASame, keys: ["branch_name_prefix"] }),
    ]);

    expect(postedQueries()).toHaveLength(2);
    expect(globalResult.rows.map((row) => row.key)).toEqual(["auto_pull"]);
    expect(checkoutFirst.rows.map((row) => row.key)).toEqual(["auto_pull"]);
    expect(checkoutSecond.rows.map((row) => row.key)).toEqual(["branch_name_prefix"]);
  });

  it("lets one caller abort before flush or in flight without cancelling siblings", async () => {
    installMockFetch();
    const through = vi.mocked(fetch).getMockImplementation()!;
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const signals: AbortSignal[] = [];

    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input) === "/api/settings/preferences/query") {
        if (init?.signal) signals.push(init.signal);
        await gate;
      }
      return through(input, init);
    });

    const preFlushAbort = new AbortController();
    const inFlightAbort = new AbortController();
    const survivor = new AbortController();

    const pPre = queryPreferences({ scope: {}, keys: ["default_thread_env_mode"] }, preFlushAbort.signal);
    const pMid = queryPreferences({ scope: {}, keys: ["auto_pull"] }, inFlightAbort.signal);
    const pKeep = queryPreferences({ scope: {}, keys: ["automatic_git_fetch_minutes"] }, survivor.signal);

    // Abort the first caller before the microtask flushes: its key is omitted from the wire request.
    preFlushAbort.abort();
    await expect(pPre).rejects.toMatchObject({ name: "AbortError" });

    // Wait a microtask so the batch flushes, then abort the second caller while in flight.
    await Promise.resolve();
    await Promise.resolve();
    expect(postedQueries()).toHaveLength(1);
    expect(postedQueries()[0]?.keys).toEqual(["auto_pull", "automatic_git_fetch_minutes"]);

    inFlightAbort.abort();
    await expect(pMid).rejects.toMatchObject({ name: "AbortError" });
    expect(signals[0]?.aborted).toBe(false);

    release();
    const kept = await pKeep;
    expect(kept.rows.map((row) => row.key)).toEqual(["automatic_git_fetch_minutes"]);
  });

  it("skips the HTTP request when every queued caller aborts before flush", async () => {
    installMockFetch();
    const first = new AbortController();
    const second = new AbortController();

    const p1 = queryPreferences({ scope: {}, keys: ["auto_pull"] }, first.signal);
    const p2 = queryPreferences({ scope: {}, keys: ["automatic_git_fetch_minutes"] }, second.signal);
    first.abort();
    second.abort();

    await expect(p1).rejects.toMatchObject({ name: "AbortError" });
    await expect(p2).rejects.toMatchObject({ name: "AbortError" });
    await Promise.resolve();
    expect(postedQueries()).toHaveLength(0);
  });

  it("aborts the underlying fetch once every in-flight caller aborts", async () => {
    const signals: AbortSignal[] = [];
    vi.stubGlobal("fetch", vi.fn((_url: string, init?: RequestInit) => {
      if (init?.signal) signals.push(init.signal);
      return new Promise<Response>((_resolve, reject) => {
        init?.signal?.addEventListener("abort", () => reject(new DOMException("The request was aborted.", "AbortError")));
      });
    }));

    const first = new AbortController();
    const second = new AbortController();
    const p1 = queryPreferences({ scope: {}, keys: ["auto_pull"] }, first.signal);
    const p2 = queryPreferences({ scope: {}, keys: ["automatic_git_fetch_minutes"] }, second.signal);

    await Promise.resolve();
    await Promise.resolve();
    expect(signals).toHaveLength(1);
    expect(signals[0]?.aborted).toBe(false);

    first.abort();
    await expect(p1).rejects.toMatchObject({ name: "AbortError" });
    expect(signals[0]?.aborted).toBe(false);

    second.abort();
    await expect(p2).rejects.toMatchObject({ name: "AbortError" });
    expect(signals[0]?.aborted).toBe(true);
  });

  it("rejects every caller in the batch when the request fails", async () => {
    const mock = installMockFetch();
    mock.fail("/api/settings/preferences/query", 1, 503, "unavailable", "Service offline.");

    const results = await Promise.allSettled([
      queryPreferences({ scope: {}, keys: ["auto_pull"] }),
      queryPreferences({ scope: {}, keys: ["automatic_git_fetch_minutes"] }),
    ]);

    expect(postedQueries()).toHaveLength(1);
    for (const outcome of results) {
      expect(outcome.status).toBe("rejected");
      if (outcome.status === "rejected") {
        expect(outcome.reason).toBeInstanceOf(ApiFailure);
        expect((outcome.reason as ApiFailure).status).toBe(503);
      }
    }
  });

  it("isolates a 400 error in a multi-caller batch so valid siblings still succeed", async () => {
    installMockFetch();
    const through = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input) === "/api/settings/preferences/query") {
        const body = JSON.parse(String(init?.body)) as { keys?: string[] };
        if (body.keys?.includes("unknown_future_key")) {
          return new Response(
            JSON.stringify({ code: "invalid_input", message: "Unknown setting unknown_future_key" }),
            { status: 400, headers: { "content-type": "application/json" } },
          );
        }
      }
      return through(input, init);
    });

    const [bad, good] = await Promise.allSettled([
      queryPreferences({ scope: {}, keys: ["unknown_future_key"] }),
      queryPreferences({ scope: {}, keys: ["auto_pull"] }),
    ]);

    expect(bad.status).toBe("rejected");
    if (bad.status === "rejected") {
      expect(bad.reason).toBeInstanceOf(ApiFailure);
      expect((bad.reason as ApiFailure).status).toBe(400);
    }
    expect(good.status).toBe("fulfilled");
    if (good.status === "fulfilled") {
      expect(good.value.rows.map((row) => row.key)).toEqual(["auto_pull"]);
    }
  });

  it("passes empty keys through unbatched alone and alongside a keyed sibling", async () => {
    installMockFetch();
    const through = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input) === "/api/settings/preferences/query") {
        const body = JSON.parse(String(init?.body)) as { scope: unknown; keys?: string[] };
        // Mirror Rust semantics: `keys: []` returns all definitions instead of zero rows.
        if (Array.isArray(body.keys) && body.keys.length === 0) {
          return through(input, {
            ...init,
            body: JSON.stringify({ scope: body.scope, keys: ["auto_pull", "branch_name_prefix"] }),
          });
        }
      }
      return through(input, init);
    });

    const alone = await queryPreferences({ scope: {}, keys: [] });
    expect(postedQueries()).toEqual([{ scope: {}, keys: [] }]);
    expect(alone.rows.map((row) => row.key)).toEqual(["auto_pull", "branch_name_prefix"]);

    vi.mocked(fetch).mockClear();
    const [all, keyed] = await Promise.all([
      queryPreferences({ scope: {}, keys: [] }),
      queryPreferences({ scope: {}, keys: ["auto_pull"] }),
    ]);

    expect(postedQueries()).toEqual([
      { scope: {}, keys: [] },
      { scope: {}, keys: ["auto_pull"] },
    ]);
    expect(all.rows.map((row) => row.key)).toEqual(["auto_pull", "branch_name_prefix"]);
    expect(keyed.rows.map((row) => row.key)).toEqual(["auto_pull"]);
  });

  it("does not coalesce a same-key query queued after updatePreferences with one queued before it", async () => {
    installMockFetch();
    const through = vi.mocked(fetch).getMockImplementation()!;
    const releases: Array<() => void> = [];
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input) === "/api/settings/preferences/query") {
        await new Promise<void>((resolve) => releases.push(resolve));
      }
      return through(input, init);
    });

    const before = queryPreferences({ scope: {}, keys: ["auto_pull"] });
    const write = updatePreferences({ scope: {}, membership_version: "bad", if_match: {}, edits: {} }).catch(() => undefined);
    const after = queryPreferences({ scope: {}, keys: ["auto_pull"] });

    // Let both microtasks flush so both queries are in flight simultaneously.
    await Promise.resolve();
    await Promise.resolve();
    expect(postedQueries()).toHaveLength(2);
    for (const release of releases) release();
    await Promise.all([before, write, after]);
  });

  it("snapshots scope and keys on enqueue so caller mutation before flush cannot corrupt the batch", async () => {
    installMockFetch();
    const scope: Record<string, unknown> = { selection: { kind: "checkout", group_key: "mock:p-app", project_id: "p-app" } };
    const keys = ["auto_pull"];
    const promise = queryPreferences({ scope, keys });

    // Mutate caller-owned objects synchronously before the microtask flushes.
    (scope.selection as Record<string, unknown>).project_id = "mutated";
    keys.push("branch_name_prefix");

    const result = await promise;
    expect(postedQueries()).toEqual([
      { scope: { selection: { kind: "checkout", group_key: "mock:p-app", project_id: "p-app" } }, keys: ["auto_pull"] },
    ]);
    expect(result.rows.map((row) => row.key)).toEqual(["auto_pull"]);
  });

  it("keeps detached pre-write batches from evicting unrelated post-write shared reads", async () => {
    installMockFetch();
    const through = vi.mocked(fetch).getMockImplementation()!;
    const releaseQuery: Array<() => void> = [];
    let releaseRead!: () => void;
    const readGate = new Promise<void>((resolve) => { releaseRead = resolve; });

    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      if (url === "/api/settings/preferences/query" && method === "POST") {
        await new Promise<void>((resolve) => releaseQuery.push(resolve));
      }
      if (url === "/api/preferences" && method === "GET") {
        await readGate;
      }
      return through(input, init);
    });

    // Queue a query, then start a write so that batch is marked detached before its microtask flushes.
    const detachedBefore = queryPreferences({ scope: {}, keys: ["auto_pull"] });
    const write = updatePreferences({ scope: {}, membership_version: "bad", if_match: {}, edits: {} }).catch(() => undefined);
    await write;

    // Start a shared read after the write settles, then let the detached pre-write query flush and settle.
    const sharedFirst = readPreferences();
    await Promise.resolve();
    await Promise.resolve();
    expect(postedQueries()).toHaveLength(1);
    for (const release of releaseQuery) release();
    await detachedBefore;

    // A concurrent shared read must still join `sharedFirst` in singleFlight rather than being evicted by the detached read.
    const sharedSecond = readPreferences();
    releaseRead();
    await Promise.all([sharedFirst, sharedSecond]);

    const preferenceGets = vi.mocked(fetch).mock.calls.filter(
      ([url, init]) => String(url) === "/api/preferences" && (init?.method ?? "GET") === "GET",
    );
    expect(preferenceGets).toHaveLength(1);
  });
});
