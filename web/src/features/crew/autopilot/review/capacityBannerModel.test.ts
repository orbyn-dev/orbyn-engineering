import { afterEach, describe, expect, it, vi } from "vitest";
import type { CapacityState } from "../../../../generated/CapacityState";
import type { HeldStart } from "../../../../generated/HeldStart";
import { capacityBannerOf, dismissedResumedAt, dismissResumedAt, RESUMED_DISMISSED_KEY } from "./capacityBannerModel";

afterEach(() => vi.restoreAllMocks());

const state = (over: Partial<CapacityState> = {}): CapacityState => ({
  project: "p-app",
  waiting: 6,
  limit: 8,
  sampling: "off",
  pause_enabled: true,
  settings_saved: true,
  plan: [],
  held: [],
  picked: [],
  ...over,
});

const held = (over: Partial<HeldStart> = {}): HeldStart => ({
  id: "held",
  kind: "background",
  key: "key",
  state: "started",
  waiting: 6,
  limit: 8,
  first_seen_unix: 1_793_900_000,
  last_seen_unix: 1_793_900_000,
  ...over,
});

describe("the Review tab's capacity banner", () => {
  it("is over while the service says a new Low-priority start would pause, with the counts of that decision", () => {
    const paused = state({ waiting: 9, paused: { waiting: 9, limit: 8 } });
    expect(capacityBannerOf(paused)).toEqual({ kind: "over", waiting: 9, limit: 8 });
  });

  it("is resumed with the newest start and the starts in its minute, and leaves an older start out", () => {
    const started = state({
      held: [
        held({ id: "newest", started_unix: 1_793_923_230 }),
        held({ id: "within", started_unix: 1_793_923_200 }),
        held({ id: "older", started_unix: 1_793_900_000 }),
        held({ id: "still-held", state: "held", started_unix: null }),
      ],
    });
    expect(capacityBannerOf(started)).toEqual({
      kind: "resumed",
      waiting: 6,
      limit: 8,
      began: 2,
      at: 1_793_923_230,
    });
  });

  it("says nothing while pause is off, whatever starts the held rows record", () => {
    const off = state({ pause_enabled: false, held: [held({ started_unix: 1_793_923_230 })] });
    expect(capacityBannerOf(off)).toBeNull();
  });

  it("says nothing when pause is on but no held start has begun", () => {
    const heldOnly = state({ held: [held({ state: "held", started_unix: null })] });
    expect(capacityBannerOf(heldOnly)).toBeNull();
  });
});

describe("the dismissed resumed banner on this device", () => {
  it("remembers exactly the resume it dismissed, and a later resume replaces it", () => {
    expect(dismissedResumedAt()).toBeNull();
    dismissResumedAt(1_793_923_230);
    expect(dismissedResumedAt()).toBe(1_793_923_230);
    expect(globalThis.localStorage.getItem(RESUMED_DISMISSED_KEY)).toBe("1793923230");
    dismissResumedAt(1_793_926_830);
    expect(dismissedResumedAt()).toBe(1_793_926_830);
  });

  it("reads nothing and does not throw where storage refuses both ways", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("Storage is blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("Storage is blocked");
    });
    expect(dismissedResumedAt()).toBeNull();
    expect(() => dismissResumedAt(1_793_923_230)).not.toThrow();
  });

  it("ignores a stored value that is not a moment", () => {
    globalThis.localStorage.setItem(RESUMED_DISMISSED_KEY, "not-a-moment");
    expect(dismissedResumedAt()).toBeNull();
  });
});
