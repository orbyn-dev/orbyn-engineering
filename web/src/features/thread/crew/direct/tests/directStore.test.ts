import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DIRECT_DRAFT_STORE_KEY,
  addDirectFailure,
  clearDirectStoreForTest,
  clearQueueEdit,
  getDirectDraft,
  getDirectFailures,
  getQueueEdit,
  reloadDirectStoreForTest,
  removeDirectFailure,
  setDirectDraft,
  setQueueEdit,
  type DirectFailure,
} from "../directStore";

const draftKey = "p1|lead|direct|U2|w2|a2";
const chiefKey = "p1|lead|chief|U2|w2|a2";
const failure = (over: Partial<DirectFailure> = {}): DirectFailure => ({
  key: "f1", clientMessageId: "cmsg-1", text: "hello", action: "send", status: "uncertain", reason: "timeout", retry: "new-id", ...over,
});
const stored = () => JSON.parse(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY) ?? "null") as {
  v: number; d: Record<string, string>; f: Record<string, DirectFailure[]>;
};

beforeEach(() => {
  window.localStorage.clear();
  clearDirectStoreForTest();
});

afterEach(() => {
  vi.restoreAllMocks();
  window.localStorage.clear();
  clearDirectStoreForTest();
});

describe("direct composer draft persistence", () => {
  it("stores drafts and failed sends under a versioned key and restores them with the same isolation key after a reload", () => {
    setDirectDraft(draftKey, "hello draft");
    setDirectDraft(chiefKey, "chief draft");
    addDirectFailure(draftKey, failure());

    const raw = stored();
    expect(raw.v).toBe(1);
    expect(raw.d).toEqual({ [draftKey]: "hello draft", [chiefKey]: "chief draft" });
    expect(raw.f[draftKey]).toEqual([failure()]);

    reloadDirectStoreForTest();
    expect(getDirectDraft(draftKey)).toBe("hello draft");
    expect(getDirectDraft(chiefKey)).toBe("chief draft");
    // A different recipient or session key never inherits another draft.
    expect(getDirectDraft("p1|lead|direct|U2|w3|a2")).toBe("");
    expect(getDirectDraft("p1|lead|direct|U3|w2|a2")).toBe("");
    expect(getDirectFailures(draftKey)).toEqual([failure()]);
    expect(getDirectFailures(chiefKey)).toEqual([]);

    removeDirectFailure(draftKey, "f1");
    reloadDirectStoreForTest();
    expect(getDirectFailures(draftKey)).toEqual([]);
    expect(getDirectDraft(draftKey)).toBe("hello draft");

    setDirectDraft(draftKey, "");
    reloadDirectStoreForTest();
    expect(getDirectDraft(draftKey)).toBe("");
  });

  it("drops wrong versions, malformed JSON and invalid entries rather than repairing them", () => {
    window.localStorage.setItem(DIRECT_DRAFT_STORE_KEY, JSON.stringify({ v: 2, d: { [draftKey]: "future" } }));
    reloadDirectStoreForTest();
    expect(getDirectDraft(draftKey)).toBe("");

    window.localStorage.setItem(DIRECT_DRAFT_STORE_KEY, "{not json");
    reloadDirectStoreForTest();
    expect(getDirectDraft(draftKey)).toBe("");

    window.localStorage.setItem(DIRECT_DRAFT_STORE_KEY, JSON.stringify({
      v: 1,
      d: { [draftKey]: "kept", "": "no key", ["k".repeat(400)]: "too long", [chiefKey]: 7 },
      f: {
        [draftKey]: [
          failure(),
          { ...failure(), key: "bad-status", status: "delivered" },
          { ...failure(), key: "bad-action", action: "resend" },
          { ...failure(), key: "bad-reason", reason: "x".repeat(500) },
        ],
      },
    }));
    reloadDirectStoreForTest();
    expect(getDirectDraft(draftKey)).toBe("kept");
    expect(getDirectDraft(chiefKey)).toBe("");
    expect(getDirectFailures(draftKey).map((entry) => entry.key)).toEqual(["f1"]);
  });

  it("keeps drafts in memory when storage is blocked or full, without throwing", () => {
    const getItem = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("blocked"); });
    const setItem = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("quota"); });
    setDirectDraft(draftKey, "kept in memory");
    expect(getDirectDraft(draftKey)).toBe("kept in memory");
    reloadDirectStoreForTest();
    expect(getDirectDraft(draftKey)).toBe("");
    getItem.mockRestore();
    setItem.mockRestore();
  });

  it("bounds persisted drafts, failures per key and total size, dropping the oldest first", () => {
    for (let index = 0; index < 105; index += 1) setDirectDraft("p1|lead|direct|U2|w" + index + "|a" + index, "d" + index);
    let raw = stored();
    expect(Object.keys(raw.d)).toHaveLength(100);
    expect(raw.d["p1|lead|direct|U2|w0|a0"]).toBeUndefined();
    expect(raw.d["p1|lead|direct|U2|w104|a104"]).toBe("d104");

    for (let index = 0; index < 25; index += 1) addDirectFailure(draftKey, failure({ key: "f" + index, clientMessageId: "cmsg-" + index }));
    raw = stored();
    expect(raw.f[draftKey]).toHaveLength(20);
    expect(raw.f[draftKey]![0]!.key).toBe("f5");

    window.localStorage.clear();
    clearDirectStoreForTest();
    const big = "x".repeat(90_000);
    for (let index = 0; index < 7; index += 1) setDirectDraft("p1|lead|direct|U2|big" + index + "|a" + index, big);
    const text = window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY) ?? "";
    expect(text.length).toBeGreaterThan(0);
    expect(text.length).toBeLessThanOrEqual(512_000);
    const bounded = JSON.parse(text) as { d: Record<string, string> };
    expect(Object.keys(bounded.d).length).toBeLessThan(7);
    expect(bounded.d["p1|lead|direct|U2|big6|a6"]).toBe(big);
    expect(bounded.d["p1|lead|direct|U2|big0|a0"]).toBeUndefined();
  });

  it("clears both memory and stored drafts in test cleanup", () => {
    setDirectDraft(draftKey, "temp");
    expect(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY)).not.toBeNull();
    clearDirectStoreForTest();
    expect(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY)).toBeNull();
    expect(getDirectDraft(draftKey)).toBe("");
  });
});

describe("queued message edit-draft persistence", () => {
  it("persists unsaved queue edits under the durable message id and clears them on request", () => {
    setDirectDraft(draftKey, "composer draft");
    setQueueEdit("m-q1", "Edited queued prompt");
    const raw = stored() as { e?: Record<string, string> };
    expect(raw.e).toEqual({ "m-q1": "Edited queued prompt" });
    reloadDirectStoreForTest();
    expect(getQueueEdit("m-q1")).toBe("Edited queued prompt");
    expect(getDirectDraft(draftKey)).toBe("composer draft");
    clearQueueEdit("m-q1");
    reloadDirectStoreForTest();
    expect(getQueueEdit("m-q1")).toBe("");
    // Clearing the last edit leaves the stored draft intact.
    expect(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY)).not.toBeNull();
  });

  it("drops invalid stored queue edits and clears them in test cleanup", () => {
    window.localStorage.setItem(DIRECT_DRAFT_STORE_KEY, JSON.stringify({
      v: 1, d: { [draftKey]: "kept" }, f: {},
      e: { "m-q1": "kept edit", "": "no key", ["k".repeat(400)]: "too long", "m-q2": 7, "m-q3": "" },
    }));
    reloadDirectStoreForTest();
    expect(getQueueEdit("m-q1")).toBe("kept edit");
    expect(getQueueEdit("m-q2")).toBe("");
    expect(getQueueEdit("m-q3")).toBe("");
    expect(getDirectDraft(draftKey)).toBe("kept");
    clearDirectStoreForTest();
    expect(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY)).toBeNull();
    expect(getQueueEdit("m-q1")).toBe("");
  });
});
