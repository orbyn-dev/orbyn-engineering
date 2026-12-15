import { readFileSync } from "node:fs";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { EngineLimits, LimitsOverview } from "../../../api/types";
import { LimitsAsking, LimitsView } from "../UsageLimits";
import { PaceBar } from "../limits/PaceBar";
import {
  collectLimitPools,
  elapsedShare,
  paceCopy,
  paceOf,
  paceOfShares,
  paceRemainingPercent,
} from "../limits/usageLimitsModel";
import { codexWindow, engine, limitsOf } from "../support/fakeUsageServer";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("usageLimitsModel pace math", () => {
  it("computes elapsedShare, paceRemainingPercent, and paceOf across boundaries", () => {
    const now = Date.parse("2026-12-15T12:00:00Z");
    const halfElapsedReset = new Date(now + 150 * 60_000).toISOString(); // 50% of 300 min left -> elapsed 0.5
    const win = { window_minutes: 300, resets_at: halfElapsedReset };

    expect(elapsedShare(win, now)).toBeCloseTo(0.5, 5);
    expect(paceRemainingPercent(win, now)).toBe(50);

    // +-5 percentage point neutral band around elapsed * 100 (= 50)
    expect(paceOfShares(55, 0.5)).toBe("on");
    expect(paceOfShares(45, 0.5)).toBe("on");
    expect(paceOfShares(55.1, 0.5)).toBe("ahead");
    expect(paceOfShares(44.9, 0.5)).toBe("under");

    expect(paceOf({ used_percent: 60, ...win }, now)).toBe("ahead");
    expect(paceOf({ used_percent: 50, ...win }, now)).toBe("on");
    expect(paceOf({ used_percent: 30, ...win }, now)).toBe("under");

    expect(paceCopy("ahead")).toContain("Ahead of pace");
    expect(paceCopy("on")).toContain("On pace");
    expect(paceCopy("under")).toContain("Under pace");
  });

  it("returns null for missing duration or reset time", () => {
    const now = Date.parse("2026-12-15T12:00:00Z");
    expect(elapsedShare({ window_minutes: null, resets_at: new Date(now + 60_000).toISOString() }, now)).toBeNull();
    expect(elapsedShare({ window_minutes: 0, resets_at: new Date(now + 60_000).toISOString() }, now)).toBeNull();
    expect(elapsedShare({ window_minutes: 300, resets_at: null }, now)).toBeNull();
    expect(elapsedShare({ window_minutes: 300, resets_at: "not-a-date" }, now)).toBeNull();
    expect(paceRemainingPercent({ window_minutes: 300, resets_at: null }, now)).toBeNull();
    expect(paceOf({ used_percent: 50, window_minutes: null, resets_at: null }, now)).toBeNull();
  });
});

describe("PaceBar component", () => {
  it("renders meter attributes, pace tick, gap clip-path, tooltip, and keeps neutral ink at 100%", () => {
    const now = Date.parse("2026-12-15T12:00:00Z");
    const resetsAt = new Date(now + 150 * 60_000).toISOString();

    const { container } = render(
      <PaceBar name="5-hour window" percent={100} windowMinutes={300} resetsAt={resetsAt} now={now} />,
    );

    const meter = screen.getByRole("meter", { name: "5-hour window" });
    expect(meter).toHaveAttribute("aria-valuenow", "100");
    expect(meter).toHaveAttribute("aria-valuetext", "100% used");

    const tick = container.querySelector(".limit-pace-tick") as HTMLElement;
    expect(tick).not.toBeNull();
    expect(tick.getAttribute("data-pace")).toBe("ahead");
    expect(tick.style.left).toContain("50%");

    const track = container.querySelector(".limit-bar-track") as HTMLElement;
    expect(track.style.clipPath).toContain("evenodd");

    const usedWrap = container.querySelector(".limit-used") as HTMLElement;
    expect(usedWrap.title).toContain("100% used · 50% of window left");
    expect(usedWrap.title).toContain("The line is where even spending would be.");
    expect(usedWrap.title).toContain("Ahead of pace");

    const paceCss = readFileSync("src/features/usage/support/usageLimitsPace.css", "utf8");
    expect(paceCss).not.toMatch(/\b(warn|amber|red)\b|--color-(warn|danger)/i);
  });

  it("hides the pace tick only when ResizeObserver measures width strictly between 0 and 6px", () => {
    let listener: ResizeObserverCallback | null = null;
    class MockResizeObserver {
      constructor(cb: ResizeObserverCallback) {
        listener = cb;
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal("ResizeObserver", MockResizeObserver);

    const now = Date.parse("2026-12-15T12:00:00Z");
    const resetsAt = new Date(now + 150 * 60_000).toISOString();
    const { container } = render(
      <PaceBar name="5-hour window" percent={40} windowMinutes={300} resetsAt={resetsAt} now={now} />,
    );

    expect(container.querySelector(".limit-pace-tick")).not.toBeNull();

    // Measured width = 0 still renders (e.g. hidden/unmeasured container)
    act(() => {
      listener?.([{ contentRect: { width: 0 } } as ResizeObserverEntry], {} as ResizeObserver);
    });
    expect(container.querySelector(".limit-pace-tick")).not.toBeNull();

    // Measured width = 4 (< 6) hides tick
    act(() => {
      listener?.([{ contentRect: { width: 4 } } as ResizeObserverEntry], {} as ResizeObserver);
    });
    expect(container.querySelector(".limit-pace-tick")).toBeNull();

    // Measured width = 120 restores tick
    act(() => {
      listener?.([{ contentRect: { width: 120 } } as ResizeObserverEntry], {} as ResizeObserver);
    });
    expect(container.querySelector(".limit-pace-tick")).not.toBeNull();
  });
});

describe("6-provider unified LimitsView and LimitsAsking", () => {
  it("renders all 6 metered providers, instance_of cursor, Last known pill, and retry rows for every unavailable engine", () => {
    const future = new Date(Date.now() + 2 * 3600_000).toISOString();
    const onRetry = vi.fn();
    const engines = [
      engine("claude", "Claude"),
      engine("codex", "Codex"),
      engine("antigravity", "Antigravity"),
      engine("cursor-work", "Cursor Work", { instance_of: "cursor" }),
      engine("opencode", "OpenCode"),
      engine("muse", "Muse"),
    ];
    const data: LimitsOverview = limitsOf(
      [
        {
          engine: "claude",
          checked_at: future,
          limits: {},
          plan: "Max",
          retained_last_good: true,
          windows: [{ id: "five_hour", label: "5 hours", used_percent: 30, window_minutes: 300, resets_at: future }],
        },
        {
          engine: "codex",
          checked_at: future,
          limits: {},
          plan: "Pro",
          windows: [codexWindow({ used_percent: 45, resets_at: future })],
        },
        {
          engine: "cursor-work",
          checked_at: future,
          limits: {},
          plan: "Team",
          billed_cents: 850,
          windows: [{ id: "autoPercentUsed", label: "Auto", used_percent: 25, window_minutes: 43200, resets_at: future }],
        },
        {
          engine: "opencode",
          checked_at: future,
          limits: {},
          plan: "Go",
          windows: [{ id: "go_5h", label: "Go 5-hour", used_percent: 60, window_minutes: 300, resets_at: future }],
        },
      ],
      [
        { engine: "antigravity", reason: "cli timeout" },
        { engine: "muse", reason: "auth error" },
      ],
    );
    const nameOf = (id: string) => engines.find((e) => e.id === id)?.name ?? id;

    render(<LimitsView data={data} nameOf={nameOf} engines={engines} onRetry={onRetry} />);

    const claudeRegion = screen.getByRole("region", { name: "Claude · Max" });
    expect(within(claudeRegion).getByText("Last known")).toBeVisible();
    expect(within(claudeRegion).getByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuenow", "30");

    expect(screen.getByRole("region", { name: "Codex · Pro" })).toBeVisible();
    const cursorRegion = screen.getByRole("region", { name: "Cursor Work · Team" });
    expect(within(cursorRegion).getByText("$8.50 billed")).toBeVisible();
    expect(within(cursorRegion).getByRole("meter", { name: "Auto" })).toHaveAttribute("aria-valuenow", "25");

    const opencodeRegion = screen.getByRole("region", { name: "OpenCode · Go" });
    expect(within(opencodeRegion).getByRole("meter", { name: "Go 5-hour" })).toHaveAttribute("aria-valuenow", "60");

    const reportedRegion = screen.getByRole("region", { name: "Reported by each engine" });
    expect(within(reportedRegion).getByText("Antigravity")).toBeVisible();
    expect(within(reportedRegion).getByText("Muse")).toBeVisible();
    const retryButtons = within(reportedRegion).getAllByRole("button", { name: "Try again" });
    expect(retryButtons).toHaveLength(2);
    fireEvent.click(retryButtons[0]!);
    fireEvent.click(retryButtons[1]!);
    expect(onRetry).toHaveBeenCalledWith("antigravity");
    expect(onRetry).toHaveBeenCalledWith("muse");
  });

  it("renders failed retry rows for claude and cursor when in data.unavailable", () => {
    const onRetry = vi.fn();
    const engines = [engine("claude", "Claude"), engine("cursor", "Cursor")];
    const data = limitsOf([], [
      { engine: "claude", reason: "rate limited" },
      { engine: "cursor", reason: "offline" },
    ]);
    render(<LimitsView data={data} nameOf={(id) => (id === "claude" ? "Claude" : "Cursor")} engines={engines} onRetry={onRetry} />);

    const reported = screen.getByRole("region", { name: "Reported by each engine" });
    expect(within(reported).getByText("Claude")).toBeVisible();
    expect(within(reported).getByText("Cursor")).toBeVisible();
    const retries = within(reported).getAllByRole("button", { name: "Try again" });
    expect(retries).toHaveLength(2);
    fireEvent.click(retries[0]!);
    fireEvent.click(retries[1]!);
    expect(onRetry).toHaveBeenCalledWith("claude");
    expect(onRetry).toHaveBeenCalledWith("cursor");
  });

  it("shows asking placeholders in LimitsAsking for installed metered non-Claude engines", () => {
    const engines = [
      engine("claude", "Claude"),
      engine("codex", "Codex"),
      engine("antigravity", "Antigravity"),
      engine("opencode", "OpenCode"),
      engine("muse", "Muse"),
    ];
    const nameOf = (id: string) => engines.find((e) => e.id === id)?.name ?? id;

    render(<LimitsAsking nameOf={nameOf} engines={engines} />);

    expect(screen.getByText("Not reported")).toBeVisible();
    expect(screen.getByText("Asking Codex…")).toBeVisible();
    expect(screen.getByText("Asking Antigravity…")).toBeVisible();
    expect(screen.getByText("Asking OpenCode…")).toBeVisible();
    expect(screen.getByText("Asking Muse…")).toBeVisible();
  });
});

describe("Multi-account pooling and credential deduplication", () => {
  it("deduplicates shared credential_fingerprint keeping freshest checked_at and excludes split/individual Codex windows", () => {
    const now = Date.parse("2026-12-15T12:00:00Z");
    const reset1 = new Date(now + 60 * 60_000).toISOString();
    const reset2 = new Date(now + 120 * 60_000).toISOString();
    const engines = [
      engine("codex", "Codex"),
      engine("codex-dup", "Codex · Dup", { instance_of: "codex" }),
      engine("codex-work", "Codex · Work", { instance_of: "codex" }),
    ];
    const engineLimits: EngineLimits[] = [
      {
        engine: "codex",
        checked_at: "2026-12-15T11:00:00Z",
        limits: {},
        plan: "Plus",
        credential_fingerprint: "fp-same",
        windows: [
          { id: "primary", label: "5 hours", used_percent: 80, window_minutes: 300, resets_at: reset1, kind: "session" },
          { id: "individual", label: "Monthly credit", used_percent: 90, window_minutes: null, resets_at: reset1 },
          { id: "codex_spark:primary", label: "Spark · 5 hours", used_percent: 95, window_minutes: 300, resets_at: reset1 },
        ],
      },
      {
        engine: "codex-dup",
        checked_at: "2026-12-15T11:55:00Z", // fresher!
        limits: {},
        plan: "Plus",
        credential_fingerprint: "fp-same",
        windows: [
          { id: "primary", label: "5 hours", used_percent: 20, window_minutes: 300, resets_at: reset1, kind: "session" },
        ],
      },
      {
        engine: "codex-work",
        checked_at: "2026-12-15T11:50:00Z",
        limits: {},
        plan: "Pro",
        credential_fingerprint: "fp-work",
        windows: [
          { id: "primary", label: "5 hours", used_percent: 60, window_minutes: 300, resets_at: reset2, kind: "session" },
        ],
      },
    ];
    const nameOf = (id: string) => engines.find((e) => e.id === id)?.name ?? id;

    const result = collectLimitPools({ engineLimits, engines, nameOf, now });
    expect(result.sharedWithByEngine.codex).toEqual(["Codex · Dup"]);
    expect(result.sharedWithByEngine["codex-dup"]).toEqual(["Codex"]);
    expect(result.pools).toHaveLength(1);

    const pool = result.pools[0]!;
    expect(pool.accountCount).toBe(2);
    expect(pool.windows).toHaveLength(1); // split & individual excluded
    const session = pool.windows[0]!;
    // Fresher codex-dup (20%) + codex-work (60%) => avg 40% used, 60% remaining
    expect(session.usedPercent).toBe(40);
    expect(session.remainingPercent).toBe(60);
    expect(session.resets[0]).toMatchObject({
      engineName: "Codex · Dup",
      restoresPercent: 10,
      resetsAt: reset1,
    });
  });

  it("suppresses session availability to 100% used when weekly limit is exhausted on Claude/Codex and renders pooled UI", () => {
    const now = Date.parse("2026-12-15T12:00:00Z");
    const sessionReset = new Date(now + 45 * 60_000).toISOString();
    const weeklyReset = new Date(now + 2 * 86_400_000).toISOString();
    const engines = [
      engine("claude", "Claude"),
      engine("claude-work", "Claude · Work", { instance_of: "claude" }),
    ];
    const data = limitsOf([
      {
        engine: "claude",
        checked_at: new Date(now).toISOString(),
        limits: {},
        plan: "Max",
        credential_fingerprint: "fp-1",
        windows: [
          { id: "five_hour", label: "5 hours", used_percent: 10, window_minutes: 300, resets_at: sessionReset, kind: "session" },
          { id: "seven_day", label: "Weekly", used_percent: 100, window_minutes: 10080, resets_at: weeklyReset, kind: "weekly" },
        ],
      },
      {
        engine: "claude-work",
        checked_at: new Date(now).toISOString(),
        limits: {},
        plan: "Max",
        credential_fingerprint: "fp-2",
        windows: [
          { id: "five_hour", label: "5 hours", used_percent: 20, window_minutes: 300, resets_at: sessionReset, kind: "session" },
          { id: "seven_day", label: "Weekly", used_percent: 40, window_minutes: 10080, resets_at: weeklyReset, kind: "weekly" },
        ],
      },
    ]);
    const nameOf = (id: string) => engines.find((e) => e.id === id)?.name ?? id;

    const { pools } = collectLimitPools({ engineLimits: data.engines, engines, nameOf, now });
    const sessionPool = pools[0]!.windows.find((w) => w.key === "session")!;
    // Account 1 weekly exhausted => session suppressed to 100%; Account 2 = 20% => avg 60%
    expect(sessionPool.usedPercent).toBe(60);
    expect(sessionPool.accounts[0]?.suppressedByWeekly).toBe(true);

    render(<LimitsView data={data} nameOf={nameOf} engines={engines} />);
    const poolSection = screen.getByRole("region", { name: "Claude pool" });
    expect(within(poolSection).getByText("Pooled across 2 accounts")).toBeVisible();
    expect(within(poolSection).getAllByText(/Next restore \+/).length).toBeGreaterThanOrEqual(1);
    expect(within(poolSection).getByRole("meter", { name: "5-hour window pooled" })).toBeInTheDocument();
  });

  it("renders Shares credentials caption when two instances share a fingerprint without creating a pool", () => {
    const future = new Date(Date.now() + 2 * 3600_000).toISOString();
    const engines = [
      engine("codex", "Codex"),
      engine("codex-alt", "Codex · Alt", { instance_of: "codex" }),
    ];
    const data = limitsOf([
      {
        engine: "codex",
        checked_at: future,
        limits: {},
        plan: null,
        credential_fingerprint: "shared-fp",
        windows: [codexWindow({ used_percent: 15, resets_at: future })],
      },
      {
        engine: "codex-alt",
        checked_at: future,
        limits: {},
        plan: null,
        credential_fingerprint: "shared-fp",
        windows: [codexWindow({ used_percent: 15, resets_at: future })],
      },
    ]);
    const nameOf = (id: string) => engines.find((e) => e.id === id)?.name ?? id;

    render(<LimitsView data={data} nameOf={nameOf} engines={engines} />);
    expect(screen.queryByText(/Pooled across/)).toBeNull();
    expect(screen.getByText("Shares credentials with Codex · Alt")).toBeVisible();
    expect(screen.getByText("Shares credentials with Codex")).toBeVisible();
  });
});
