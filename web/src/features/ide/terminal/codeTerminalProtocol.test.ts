import { afterEach, describe, expect, it, vi } from "vitest";
import {
  classifyTerminalClose,
  classifyUpgradeFailureError,
  DEFAULT_TERMINAL_COLS,
  DEFAULT_TERMINAL_ROWS,
  estimateTerminalSize,
  formatExitLabel,
  MAX_TERMINAL_COLS,
  MAX_TERMINAL_ROWS,
  MIN_TERMINAL_COLS,
  MIN_TERMINAL_ROWS,
  probePreUpgradeFailure,
  readStoredTerminalId,
  resolveCheckoutFilePath,
  writeStoredTerminalId,
} from "./codeTerminalProtocol";

afterEach(() => {
  window.sessionStorage.clear();
  vi.restoreAllMocks();
});

describe("classifyTerminalClose", () => {
  it("classifies clean shell exits from 1000 exited:<code> and 4000", () => {
    expect(classifyTerminalClose({ code: 1000, reason: "exited:0" })).toEqual({ kind: "exited", exitCode: 0 });
    expect(classifyTerminalClose({ code: 1000, reason: "exited:130" })).toEqual({ kind: "exited", exitCode: 130 });
    expect(classifyTerminalClose({ code: 1000, reason: "exited:-1" })).toEqual({ kind: "exited", exitCode: -1 });
    expect(classifyTerminalClose({ code: 1000, reason: "exited" })).toEqual({ kind: "exited", exitCode: null });
    expect(classifyTerminalClose({ code: 4000, reason: "exit:2" })).toEqual({ kind: "exited", exitCode: 2 });
    expect(classifyTerminalClose({ code: 4000, reason: "" })).toEqual({ kind: "exited", exitCode: null });
  });

  it("classifies checkout lock, person auth failure, and unexpected transport drops distinctly", () => {
    expect(classifyTerminalClose({ code: 4003, reason: "checkout_locked" })).toEqual({ kind: "locked" });
    expect(classifyTerminalClose({ code: 1000, reason: "checkout_locked" })).toEqual({ kind: "locked" });
    expect(classifyTerminalClose({ code: 4001, reason: "person_required" })).toEqual({ kind: "auth" });
    expect(classifyTerminalClose({ code: 1008, reason: "unauthorized" })).toEqual({ kind: "auth" });
    expect(classifyTerminalClose({ code: 1006, reason: "" })).toEqual({ kind: "disconnected" });
    expect(classifyTerminalClose({ code: 4004, reason: "not_found" })).toEqual({ kind: "disconnected" });
  });

  it("formats exit labels cleanly", () => {
    expect(formatExitLabel(0)).toBe("Exited (0)");
    expect(formatExitLabel(127)).toBe("Exited (127)");
    expect(formatExitLabel(null)).toBe("Exited");
  });
});

describe("estimateTerminalSize", () => {
  it("computes fitted cols/rows and clamps bounds", () => {
    const fitted = estimateTerminalSize(800, 320, 13);
    expect(fitted.cols).toBeGreaterThanOrEqual(80);
    expect(fitted.rows).toBeGreaterThanOrEqual(15);
    expect(estimateTerminalSize(40, 20, 13)).toEqual({ cols: MIN_TERMINAL_COLS, rows: MIN_TERMINAL_ROWS });
    expect(estimateTerminalSize(10_000, 10_000, 12)).toEqual({ cols: MAX_TERMINAL_COLS, rows: MAX_TERMINAL_ROWS });
    expect(estimateTerminalSize(0, 0, 13)).toEqual({ cols: DEFAULT_TERMINAL_COLS, rows: DEFAULT_TERMINAL_ROWS });
  });
});

describe("resolveCheckoutFilePath", () => {
  it("resolves checkout-relative and inside-checkout absolute paths while blocking traversal", () => {
    expect(resolveCheckoutFilePath("src/app.ts")).toBe("src/app.ts");
    expect(resolveCheckoutFilePath("./src/app.ts")).toBe("src/app.ts");
    expect(resolveCheckoutFilePath("/repo/work/src/app.ts", "/repo/work")).toBe("src/app.ts");
    expect(resolveCheckoutFilePath("C:\\repo\\src\\app.ts", "C:\\repo")).toBe("src/app.ts");
    expect(resolveCheckoutFilePath("C:foo.ts", "C:\\repo")).toBeNull();
    expect(resolveCheckoutFilePath("../outside.ts", "/repo/work")).toBeNull();
    expect(resolveCheckoutFilePath("/etc/passwd", "/repo/work")).toBeNull();
    expect(resolveCheckoutFilePath("/repo/work-other/a.ts", "/repo/work")).toBeNull();
  });
});

describe("terminalId sessionStorage persistence", () => {
  it("persists per checkout key and clears stale values cleanly", () => {
    expect(readStoredTerminalId("checkout-a")).toBeUndefined();
    writeStoredTerminalId("checkout-a", "term-2");
    expect(readStoredTerminalId("checkout-a")).toBe("term-2");
    expect(readStoredTerminalId("checkout-b")).toBeUndefined();
    writeStoredTerminalId("checkout-a", undefined);
    expect(readStoredTerminalId("checkout-a")).toBeUndefined();

    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("denied"); });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("denied"); });
    expect(readStoredTerminalId("checkout-a")).toBeUndefined();
    expect(() => writeStoredTerminalId("checkout-a", "term-3")).not.toThrow();
  });
});

describe("probePreUpgradeFailure", () => {
  it("classifies auth, lock, exited, and transient errors accurately", async () => {
    expect(classifyUpgradeFailureError({ code: "person_required", status: 403 })).toBe("auth");
    expect(classifyUpgradeFailureError({ code: "desktop_required", status: 403 })).toBe("auth");
    expect(classifyUpgradeFailureError({ status: 401 })).toBe("auth");
    expect(classifyUpgradeFailureError({ code: "policy_denied", status: 403 })).toBe("locked");
    expect(classifyUpgradeFailureError({ status: 403 })).toBe("locked");
    expect(classifyUpgradeFailureError(new TypeError("Failed to fetch"))).toBe("disconnected");

    await expect(
      probePreUpgradeFailure({
        id: "t1",
        observe: false,
        listTerminals: async () => { throw { code: "person_required", status: 403 }; },
      }),
    ).resolves.toEqual({ kind: "auth" });

    await expect(
      probePreUpgradeFailure({
        id: "t1",
        observe: false,
        listTerminals: async () => [],
        isCheckoutLocked: async () => true,
      }),
    ).resolves.toEqual({ kind: "locked" });

    const isCheckoutLocked = vi.fn().mockResolvedValue(true);
    await expect(
      probePreUpgradeFailure({
        id: "t1",
        observe: true,
        listTerminals: async () => [],
        isCheckoutLocked,
      }),
    ).resolves.toEqual({ kind: "disconnected" });
    expect(isCheckoutLocked).not.toHaveBeenCalled();

    await expect(
      probePreUpgradeFailure({
        id: "t1",
        observe: false,
        listTerminals: async () => [
          {
            id: "t1",
            thread_id: "c",
            title: "one",
            group: "one",
            direction: null,
            alive: false,
            exit_code: 9,
            clients: 0,
            script: null,
            created_at: "",
          },
        ],
      }),
    ).resolves.toEqual({ kind: "exited", exitCode: 9 });

    await expect(
      probePreUpgradeFailure({
        id: "t1",
        observe: false,
        listTerminals: async () => { throw new TypeError("Failed to fetch"); },
      }),
    ).resolves.toEqual({ kind: "disconnected" });
  });
});
