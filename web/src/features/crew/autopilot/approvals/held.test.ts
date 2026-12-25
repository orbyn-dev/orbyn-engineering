import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { AutopilotHeld } from "../../../../generated/AutopilotHeld";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { decidedLine, heldRow, phaseOf, titleOfCommand, useHeldCommands } from "./held";
import { afterKeyboardRelease, isPersonsClick, type Gesture } from "./presence";
import { inApp, randomNonce } from "./test-support";

let mock: MockApi;
const invoke = vi.fn<(command: string, args?: Record<string, unknown>) => unknown>();

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  invoke.mockReset();
  invoke.mockImplementation(async () => randomNonce());
});

afterEach(() => {
  vi.unstubAllGlobals();
});

const calls = (part: string) => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes(part));

const gesture = (over: Partial<Gesture["nativeEvent"]> = {}): Gesture => ({
  nativeEvent: { isTrusted: true, type: "click", detail: 1, ...over },
});

const item = (over: Partial<AutopilotHeld> = {}): AutopilotHeld => ({
  id: "h1",
  task_id: "task-1",
  crew_id: "crew-1",
  kind: "command",
  command: 'psql "$DB" -c "DELETE FROM orders"\nsecond line',
  reason: "The command is not in the brief",
  state: "held",
  readable: true,
  age_secs: 120,
  expires_in_secs: 480,
  ...over,
});

async function mountHeld(scenario: `crew-${string}`, desktop = true) {
  mock.reset(scenario);
  await inApp(desktop, invoke);
  const onAnswered = vi.fn();
  const hook = renderHook(() => useHeldCommands(onAnswered));
  await waitFor(() => expect(hook.result.current.rows.length).toBeGreaterThan(0));
  return { ...hook, onAnswered };
}

describe("presence guards", () => {
  it("isPersonsClick accepts only trusted click events and rejects untrusted or non-click gestures", () => {
    expect(isPersonsClick(gesture())).toBe(true);
    expect(isPersonsClick(gesture({ detail: 0 }))).toBe(true);
    expect(isPersonsClick(gesture({ isTrusted: false }))).toBe(false);
    expect(isPersonsClick(gesture({ isTrusted: false, detail: 0 }))).toBe(false);
    expect(isPersonsClick(gesture({ type: "keydown" }))).toBe(false);
    expect(isPersonsClick(gesture({ type: "mousedown" }))).toBe(false);
  });

  it("afterKeyboardRelease waits for Enter keyup on keyboard clicks and resolves immediately otherwise", async () => {
    // Mouse click does not wait even while Enter is held down.
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    let mouseDone = false;
    await afterKeyboardRelease(gesture({ detail: 1 })).then(() => {
      mouseDone = true;
    });
    expect(mouseDone).toBe(true);

    // Keyboard click (detail === 0) while Enter is down waits until Enter keyup.
    let enterDone = false;
    const waiting = afterKeyboardRelease(gesture({ detail: 0 })).then(() => {
      enterDone = true;
    });
    for (let i = 0; i < 6; i += 1) await Promise.resolve();
    expect(enterDone).toBe(false);
    window.dispatchEvent(new KeyboardEvent("keyup", { key: "Enter" }));
    await waiting;
    expect(enterDone).toBe(true);

    // Keyboard click without Enter down (e.g. Space) resolves immediately.
    let spaceDone = false;
    await afterKeyboardRelease(gesture({ detail: 0 })).then(() => {
      spaceDone = true;
    });
    expect(spaceDone).toBe(true);
  });
});

describe("held pure helpers", () => {
  const now = new Date(2026, 10, 12, 15, 4, 0).getTime();

  it("titleOfCommand takes the first trimmed line, falls back to 'A command', and truncates long lines", () => {
    expect(titleOfCommand("  ls -la\nrm -rf x")).toBe("ls -la");
    expect(titleOfCommand("   \nsecond")).toBe("A command");
    const long = titleOfCommand("x".repeat(120));
    expect(long).toHaveLength(90);
    expect(long.endsWith("…")).toBe(true);
  });

  it("phaseOf reports open, expired, and decided from both state and closed overrides", () => {
    const openHeld = heldRow(item(), 600, now, null, false)!.held!;
    expect(phaseOf(openHeld)).toBe("open");
    expect(phaseOf(openHeld, "expired")).toBe("expired");
    expect(phaseOf(openHeld, "decided")).toBe("decided");
    expect(phaseOf({ ...openHeld, state: "expired" })).toBe("expired");
    for (const state of ["denied", "approved", "used", "dismissed"] as const) {
      expect(phaseOf({ ...openHeld, state })).toBe("decided");
    }
  });

  it("decidedLine formats who decided and when", () => {
    expect(decidedLine("denied", null, false)).toEqual({ sentence: "Denied.", fact: "Denied" });
    expect(decidedLine("denied", "15:20", true)).toEqual({
      sentence: "Denied by you on this device at 15:20.",
      fact: "15:20 · Denied by you on this device",
    });
    expect(decidedLine("denied", null, true).sentence).toBe("Denied by you on this device.");
    expect(decidedLine("approved", "15:20", true).sentence).toBe("Approved by you at 15:20.");
    expect(decidedLine("dismissed", null, true).sentence).toBe("Dismissed by you on this device.");
    expect(decidedLine("held", null, true)).toEqual({ sentence: null, fact: null });
  });
});

describe("useHeldCommands.approve", () => {
  it("ignores untrusted clicks and enforces single-flight approving.current while a shell prompt is open", async () => {
    let resolveNonce: (value: string) => void = () => undefined;
    invoke.mockImplementation(() => new Promise<string>((resolve) => {
      resolveNonce = resolve;
    }));
    const { result, onAnswered } = await mountHeld("crew-held");
    const row = result.current.rows.find((one) => one.id === "hold-orders")!;

    await act(async () => {
      await result.current.approve("hold-orders", gesture({ isTrusted: false }));
    });
    expect(invoke).not.toHaveBeenCalled();
    expect(calls("approve-once")).toHaveLength(0);

    let first!: Promise<void>;
    await act(async () => {
      first = result.current.approve("hold-orders", gesture());
    });
    expect(result.current.control(row).asking).toBe(true);

    // Concurrent calls while the first prompt is in flight are dropped by approving.current.
    await act(async () => {
      await result.current.approve("hold-orders", gesture());
      await result.current.approve("hold-s3", gesture());
    });
    expect(invoke).toHaveBeenCalledTimes(1);

    await act(async () => {
      resolveNonce(randomNonce());
      await first;
    });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(calls("/api/crew/approvals/hold-orders/approve-once")).toHaveLength(1);
    expect(onAnswered).toHaveBeenCalledTimes(1);
    expect(result.current.control(row).asking).toBe(false);
  });

  it("refuses 403 presence_required and desktop_required without retrying", async () => {
    const { result } = await mountHeld("crew-held-unconfirmed");
    const row = result.current.rows.find((one) => one.id === "hold-orders")!;
    await act(async () => {
      await result.current.approve("hold-orders", gesture());
    });
    expect(result.current.control(row).refused).toBe(true);
    expect(result.current.control(row).closed).toBeNull();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(calls("approve-once")).toHaveLength(1);

    // desktop_required takes the same refusal path.
    const real = fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
      if (String(input).includes("/approve-once")) {
        return new Response(JSON.stringify({ code: "desktop_required", message: "Desktop app required" }), { status: 403 });
      }
      return real(input, init);
    }));
    await act(async () => {
      await result.current.approve("hold-orders", gesture());
    });
    expect(result.current.control(row).refused).toBe(true);
    expect(result.current.control(row).error).toBeNull();
  });

  it("handles policy_denied by closing the hold as decided", async () => {
    const { result } = await mountHeld("crew-held-hardrule");
    const row = result.current.rows.find((one) => one.id === "hold-orders")!;
    await act(async () => {
      await result.current.approve("hold-orders", gesture());
    });
    expect(result.current.control(row).closed).toBe("decided");
    expect(result.current.control(row).refused).toBe(false);
    await waitFor(() => expect(result.current.waiting).toBe(2));
  });

  it("handles 410 expired by closing the hold as expired", async () => {
    const { result } = await mountHeld("crew-held-expired");
    const row = result.current.rows.find((one) => one.id === "hold-orders")!;
    await act(async () => {
      await result.current.approve("hold-orders", gesture());
    });
    expect(result.current.control(row).closed).toBe("expired");
    expect(result.current.control(row).refused).toBe(false);
    await waitFor(() => expect(result.current.waiting).toBe(2));
  });

  describe("NETWORK_ERROR re-read recovery", () => {
    it("says it couldn't tell when both approve-once and the re-read fail", async () => {
      const { result } = await mountHeld("crew-held");
      const row = result.current.rows.find((one) => one.id === "hold-orders")!;
      const real = fetch;
      vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
        const url = String(input);
        if (url.includes("/approve-once") || url.endsWith("/approvals/held")) throw new TypeError("Failed to fetch");
        return real(input, init);
      }));
      await act(async () => {
        await result.current.approve("hold-orders", gesture());
      });
      expect(result.current.control(row).error).toBe("Couldn’t tell whether it was approved. Check the approval log before trying again.");
    });

    it("recovers as approved when the request landed and only the answer was lost", async () => {
      const { result, onAnswered } = await mountHeld("crew-held");
      const row = result.current.rows.find((one) => one.id === "hold-orders")!;
      const real = fetch;
      let dropped = false;
      vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
        if (String(input).includes("/approve-once") && !dropped) {
          dropped = true;
          await real(input, init);
          throw new TypeError("Failed to fetch");
        }
        return real(input, init);
      }));
      await act(async () => {
        await result.current.approve("hold-orders", gesture());
      });
      expect(result.current.control(row).error).toBeNull();
      expect(onAnswered).toHaveBeenCalledTimes(1);
      await waitFor(() => expect(result.current.waiting).toBe(2));
    });

    it("says the request is still held when the re-read confirms it never landed", async () => {
      const { result } = await mountHeld("crew-held");
      const row = result.current.rows.find((one) => one.id === "hold-orders")!;
      const real = fetch;
      let dropped = false;
      vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
        if (String(input).includes("/approve-once") && !dropped) {
          dropped = true;
          throw new TypeError("Failed to fetch");
        }
        return real(input, init);
      }));
      await act(async () => {
        await result.current.approve("hold-orders", gesture());
      });
      expect(result.current.control(row).error).toBe("Can’t reach the Orbyn service. Nothing was changed. The request is still held.");
      expect(result.current.control(row).refused).toBe(false);
    });

    it("does not fall into approveOnce recovery when verifyOnApprove pre-check fails with NETWORK_ERROR", async () => {
      mock.reset("crew-held");
      await inApp(true, invoke);
      const onAnswered = vi.fn();
      const { result } = renderHook(() => useHeldCommands(onAnswered, true));
      await waitFor(() => expect(result.current.rows.length).toBeGreaterThan(0));
      const row = result.current.rows.find((one) => one.id === "hold-orders")!;
      let heldFails = 0;
      const real = fetch;
      vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
        if (String(input).endsWith("/approvals/held")) {
          heldFails += 1;
          throw new TypeError("Failed to fetch");
        }
        return real(input, init);
      }));
      await act(async () => {
        await result.current.approve("hold-orders", gesture());
      });
      expect(calls("/approve-once")).toHaveLength(0);
      expect(heldFails).toBe(1);
      expect(result.current.control(row).error).toBe("Can’t reach the Orbyn service. Nothing was changed. The request is still held.");
    });
  });
});
