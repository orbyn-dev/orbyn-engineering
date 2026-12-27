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
  it("renders meter attributes, pace tick, gap clip-path, tooltip, and semantic limit tone at 100%", () => {
    const now = Date.parse("2026-12-15T12:00:00Z");
    const resetsAt = new Date(now + 150 * 60_000).toISOString();

    const { container } = render(
      <PaceBar name="5-hour window" percent={100} windowMinutes={300} resetsAt={resetsAt} now={now} />,
    );

    const meter = screen.getByRole("meter", { name: "5-hour window" });
    expect(meter).toHaveAttribute("aria-valuenow", "100");
    expect(meter).toHaveAttribute("aria-valuetext", "100% used");
    expect(meter).toHaveAttribute("data-limit-tone", "danger");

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
    expect(paceCss).toMatch(/\[data-limit-tone="warn"\][\s\S]*--color-amberSolid/);
    expect(paceCss).toMatch(/\[data-limit-tone="danger"\][\s\S]*--color-danger/);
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

  it("uses exact usedPercent for pace boundary math while displaying rounded percent", () => {
    const now = Date.parse("2026-12-15T12:00:00Z");
    const resetsAt = new Date(now + 150 * 60_000).toISOString(); // elapsed = 0.5 -> 50%

    const { container } = render(
      <PaceBar name="5-hour window" percent={55} usedPercent={55.4} windowMinutes={300} resetsAt={resetsAt} now={now} />,
    );

    expect(screen.getByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuenow", "55");
    expect(screen.getByText("55% used")).toBeVisible();
    const tag = container.querySelector(".limit-pace-tag") as HTMLElement;
    expect(tag).toHaveTextContent("Ahead of pace");
    expect(tag.getAttribute("data-pace")).toBe("ahead");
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
    fireEvent.click(within(reportedRegion).getByRole("button", { name: "Try again for Antigravity" }));
    fireEvent.click(within(reportedRegion).getByRole("button", { name: "Try again for Muse" }));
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
    fireEvent.click(within(reported).getByRole("button", { name: "Try again for Claude" }));
    fireEvent.click(within(reported).getByRole("button", { name: "Try again for Cursor" }));
    expect(onRetry).toHaveBeenCalledWith("claude");
    expect(onRetry).toHaveBeenCalledWith("cursor");
  });

  it("shows neutral asking placeholders in LimitsAsking for all installed metered engines including Claude (UX-197)", () => {
    const engines = [engine("claude", "Claude"), engine("codex", "Codex"), engine("antigravity", "Antigravity"), engine("opencode", "OpenCode"), engine("muse", "Muse")];
    const nameOf = (id: string) => engines.find((e) => e.id === id)?.name ?? id;

    const { rerender } = render(<LimitsAsking nameOf={nameOf} engines={engines} />);
    expect(screen.queryByText("Not reported")).toBeNull();
    expect(screen.queryByText(/doesn’t report a limit/i)).toBeNull();
    for (const label of ["Asking Claude…", "Asking Codex…", "Asking Antigravity…", "Asking OpenCode…", "Asking Muse…"]) {
      expect(screen.getByText(label)).toBeVisible();
    }

    const future = new Date(Date.now() + 3 * 3600_000).toISOString();
    rerender(
      <LimitsView
        nameOf={nameOf}
        engines={engines}
        data={{
          pooled: [],
          engines: [{ engine: "claude", checked_at: "2026-12-15T12:00:00Z", limits: null, plan: "Max", windows: [{ id: "five_hour", label: "5-hour window", used_percent: 34, window_minutes: 300, resets_at: future }], retained_last_good: false }],
          unavailable: [],
        }}
      />,
    );
    expect(screen.queryByText("Asking Claude…")).toBeNull();
    expect(screen.getByRole("group", { name: "5-hour window" })).toBeVisible();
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
    // LimitsView and the pooled restore filter compare reset times with Date.now(), so anchor
    // the fixture to the real clock instead of a fixed date that the clock eventually passes.
    const now = Date.now();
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

  it("pools multi-account Cursor, Antigravity, Claude model:*, and OpenCode budgets without key collisions or duplicate segments", () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const now = Date.parse("2026-12-15T12:00:00Z");
      const future = new Date(now + 120 * 60_000).toISOString();
      const engines = [
        engine("cursor", "Cursor"),
        engine("cursor-work", "Cursor · Work", { instance_of: "cursor" }),
        engine("antigravity", "Antigravity"),
        engine("antigravity-work", "Antigravity · Work", { instance_of: "antigravity" }),
        engine("claude", "Claude"),
        engine("claude-work", "Claude · Work", { instance_of: "claude" }),
        engine("opencode", "OpenCode"),
        engine("opencode-work", "OpenCode · Work", { instance_of: "opencode" }),
      ];
      const data = limitsOf([
        {
          engine: "cursor",
          checked_at: new Date(now).toISOString(),
          limits: {},
          plan: "Pro",
          credential_fingerprint: "cur-1",
          windows: [
            { id: "totalPercentUsed", label: "Overall", used_percent: 40, window_minutes: 43200, resets_at: future, kind: "monthly" },
            { id: "autoPercentUsed", label: "Auto", used_percent: 20, window_minutes: 43200, resets_at: future, kind: "monthly" },
            { id: "apiPercentUsed", label: "API", used_percent: 10, window_minutes: 43200, resets_at: future, kind: "monthly" },
          ],
        },
        {
          engine: "cursor-work",
          checked_at: new Date(now).toISOString(),
          limits: {},
          plan: "Team",
          credential_fingerprint: "cur-2",
          windows: [
            { id: "totalPercentUsed", label: "Overall", used_percent: 60, window_minutes: 43200, resets_at: future, kind: "monthly" },
            { id: "autoPercentUsed", label: "Auto", used_percent: 50, window_minutes: 43200, resets_at: future, kind: "monthly" },
            { id: "apiPercentUsed", label: "API", used_percent: 30, window_minutes: 43200, resets_at: future, kind: "monthly" },
          ],
        },
        {
          engine: "antigravity",
          checked_at: new Date(now).toISOString(),
          limits: {},
          plan: "AI Pro",
          credential_fingerprint: "ag-1",
          windows: [
            { id: "gemini-5h", label: "Gemini Session", used_percent: 10, window_minutes: 300, resets_at: future, kind: "session" },
            { id: "3p-5h", label: "3P Session", used_percent: 50, window_minutes: 300, resets_at: future, kind: "session" },
            { id: "gemini-weekly", label: "Gemini Weekly", used_percent: 15, window_minutes: 10080, resets_at: future, kind: "weekly" },
            { id: "3p-weekly", label: "3P Weekly", used_percent: 45, window_minutes: 10080, resets_at: future, kind: "weekly" },
          ],
        },
        {
          engine: "antigravity-work",
          checked_at: new Date(now).toISOString(),
          limits: {},
          plan: "AI Pro",
          credential_fingerprint: "ag-2",
          windows: [
            { id: "gemini-5h", label: "Gemini Session", used_percent: 30, window_minutes: 300, resets_at: future, kind: "session" },
            { id: "3p-5h", label: "3P Session", used_percent: 70, window_minutes: 300, resets_at: future, kind: "session" },
            { id: "gemini-weekly", label: "Gemini Weekly", used_percent: 25, window_minutes: 10080, resets_at: future, kind: "weekly" },
            { id: "3p-weekly", label: "3P Weekly", used_percent: 55, window_minutes: 10080, resets_at: future, kind: "weekly" },
          ],
        },
        {
          engine: "claude",
          checked_at: new Date(now).toISOString(),
          limits: {},
          plan: "Max",
          credential_fingerprint: "cl-1",
          windows: [
            { id: "five_hour", label: "Session", used_percent: 20, window_minutes: 300, resets_at: future, kind: "session" },
            { id: "seven_day", label: "Weekly", used_percent: 30, window_minutes: 10080, resets_at: future, kind: "weekly" },
            { id: "model:Opus", label: "Weekly · Opus", used_percent: 80, window_minutes: 10080, resets_at: future, kind: "weekly" },
            // Duplicate poolKey ("session") on the same account must deduplicate to 1 slice per account.
            { id: "session", label: "Session alias", used_percent: 10, window_minutes: 300, resets_at: future, kind: "session" },
          ],
        },
        {
          engine: "claude-work",
          checked_at: new Date(now).toISOString(),
          limits: {},
          plan: "Max",
          credential_fingerprint: "cl-2",
          windows: [
            { id: "five_hour", label: "Session", used_percent: 40, window_minutes: 300, resets_at: future, kind: "session" },
            { id: "seven_day", label: "Weekly", used_percent: 50, window_minutes: 10080, resets_at: future, kind: "weekly" },
            { id: "model:Opus", label: "Weekly · Opus", used_percent: 60, window_minutes: 10080, resets_at: future, kind: "weekly" },
          ],
        },
        {
          engine: "opencode",
          checked_at: new Date(now).toISOString(),
          limits: {},
          plan: "Go",
          credential_fingerprint: "oc-1",
          windows: [
            { id: "budget_1", label: "Budget 1", used_percent: 10, window_minutes: 43200, resets_at: future, kind: "other" },
            { id: "budget_2", label: "Budget 2", used_percent: 50, window_minutes: 43200, resets_at: future, kind: "other" },
          ],
        },
        {
          engine: "opencode-work",
          checked_at: new Date(now).toISOString(),
          limits: {},
          plan: "Go",
          credential_fingerprint: "oc-2",
          windows: [
            { id: "budget_1", label: "Budget 1", used_percent: 30, window_minutes: 43200, resets_at: future, kind: "other" },
            { id: "budget_2", label: "Budget 2", used_percent: 70, window_minutes: 43200, resets_at: future, kind: "other" },
          ],
        },
      ]);
      const nameOf = (id: string) => engines.find((e) => e.id === id)?.name ?? id;

      const { pools } = collectLimitPools({ engineLimits: data.engines, engines, nameOf, now });
      expect(pools).toHaveLength(4);

      const byFamily = new Map(pools.map((p) => [p.family, p]));
      const cursorPool = byFamily.get("cursor")!;
      expect(cursorPool.accountCount).toBe(2);
      expect(cursorPool.windows.map((w) => [w.label, w.usedPercent])).toEqual([
        ["Total", 50],
        ["Auto", 35],
        ["API", 20],
      ]);

      const agPool = byFamily.get("antigravity")!;
      expect(agPool.accountCount).toBe(2);
      expect(agPool.windows.map((w) => [w.label, w.usedPercent])).toEqual([
        ["Gemini Session", 20],
        ["3P Session", 60],
        ["Gemini Weekly", 20],
        ["3P Weekly", 50],
      ]);

      const claudePool = byFamily.get("claude")!;
      expect(claudePool.accountCount).toBe(2);
      expect(claudePool.windows.map((w) => [w.label, w.usedPercent])).toEqual([
        ["5-hour window", 30],
        ["Weekly limit", 40],
        ["Weekly · Opus", 70],
      ]);
      for (const win of claudePool.windows) {
        expect(win.accounts).toHaveLength(2);
      }

      const ocPool = byFamily.get("opencode")!;
      expect(ocPool.accountCount).toBe(2);
      expect(ocPool.windows.map((w) => [w.label, w.usedPercent])).toEqual([
        ["Budget 1", 20],
        ["Budget 2", 60],
      ]);

      for (const pool of pools) {
        const keys = pool.windows.map((w) => w.key);
        expect(new Set(keys).size).toBe(keys.length);
      }

      render(<LimitsView data={data} nameOf={nameOf} engines={engines} />);
      expect(screen.getByRole("meter", { name: "Auto pooled" })).toBeInTheDocument();
      expect(screen.getByRole("meter", { name: "API pooled" })).toBeInTheDocument();
      expect(screen.getByRole("meter", { name: "Gemini Session pooled" })).toBeInTheDocument();
      expect(screen.getByRole("meter", { name: "3P Session pooled" })).toBeInTheDocument();
      expect(screen.getByRole("meter", { name: "Weekly · Opus pooled" })).toBeInTheDocument();
      expect(screen.getByRole("meter", { name: "Budget 1 pooled" })).toBeInTheDocument();
      expect(screen.getByRole("meter", { name: "Budget 2 pooled" })).toBeInTheDocument();
      expect(consoleError).not.toHaveBeenCalled();
    } finally {
      consoleError.mockRestore();
    }
  });
});
