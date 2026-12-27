// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { DeviceUsageSummary, EngineUsage } from "../../api/types";
import {
  axisTicks,
  cacheHit,
  CANONICAL_USAGE_PROVIDERS,
  costBreakdown,
  costPerMillion,
  defaultProviderLabel,
  deviceShares,
  engineShares,
  formatOsLabel,
  formatSyncAge,
  modelTrend,
  orderedProviderIds,
  periodDates,
  usageSpendSummary,
  usageTotals,
} from "./usageModel";
import { formatTokens } from "../../lib/format";
import { cacheHitOf } from "./usageReadings";

const engine = (over: Partial<EngineUsage>): EngineUsage => ({
  engine: "codex",
  status: "scanned",
  files_scanned: 1,
  files_skipped: 0,
  history_path: null,
  models: [],
  days: [],
  ...over,
});

const model = (name: string, tokens: number, cost: number | null) => ({
  model: name,
  input_tokens: tokens,
  output_tokens: 0,
  cache_read_tokens: 0,
  cache_write_tokens: 0,
  estimated_cost: cost,
  cost_split: cost === null ? null : { input: cost, output: 0, cache_read: 0, cache_write: 0 },
  tiers: [{ tier: "standard", tokens, estimated_cost: cost }],
  unpriced_tokens: cost === null ? tokens : 0,
  days: [] as { date: string; tokens: number; estimated_cost: number | null }[],
});

describe("usage totals", () => {
  it("adds what is priced and marks the rest unknown, never zero", () => {
    const totals = usageTotals(
      [
        engine({ models: [model("a", 100, 2), model("b", 50, null)] }),
        engine({ engine: "claude", models: [model("c", 10, null)] }),
        engine({ engine: "empty", status: "no_history" }),
      ],
      7,
      new Date("2026-10-31T12:00:00Z"),
    );
    expect(totals.tokens).toBe(160);
    expect(totals.cost).toBe(2);
    expect(totals.unpriced).toBe(true);
    expect(totals.engines.map((entry) => entry.engine)).toEqual(["codex", "claude"]);
    expect(totals.engines[1]?.cost).toBeNull();
  });

  it("has no cost at all when nothing is priced", () => {
    const totals = usageTotals([engine({ models: [model("a", 1, null)] })], 1, new Date());
    expect(totals.cost).toBeNull();
  });
});

describe("usage formatting", () => {
  it("shortens tokens the way the reference does", () => {
    expect(formatTokens(5_790_000_000)).toBe("5.79B");
    expect(formatTokens(474_000_000)).toBe("474M");
    expect(formatTokens(79_200_000)).toBe("79.2M");
    expect(formatTokens(950)).toBe("950");
  });

  it("lists every day of a period, oldest first", () => {
    expect(periodDates(3, new Date("2026-11-01T12:00:00Z"))).toEqual(["2026-10-30", "2026-10-31", "2026-11-01"]);
  });

  it("steps the axis past the largest value", () => {
    expect(axisTicks(1_800)).toEqual([0, 500, 1000, 1500, 2000]);
    expect(axisTicks(0)).toEqual([0]);
  });
});

describe("cost split", () => {
  it("adds token-type costs and keeps an unpriced tier unknown", () => {
    const fast = {
      ...model("f", 30, 6),
      cost_split: { input: 4, output: 2, cache_read: 0, cache_write: 0 },
      tiers: [
        { tier: "standard", tokens: 10, estimated_cost: 1 },
        { tier: "fast", tokens: 20, estimated_cost: 5 },
        { tier: "priority", tokens: 7, estimated_cost: null },
      ],
      unpriced_tokens: 7,
    };
    const { split, tiers } = costBreakdown([model("a", 100, 2), fast]);
    expect(split).toEqual({ input: 6, output: 2, cache_read: 0, cache_write: 0 });
    expect(tiers).toEqual([
      { tier: "standard", tokens: 110, cost: 3, unpricedTokens: 0 },
      { tier: "fast", tokens: 20, cost: 5, unpricedTokens: 0 },
      { tier: "priority", tokens: 7, cost: null, unpricedTokens: 7 },
    ]);
    expect(costBreakdown([model("b", 5, null)]).split).toBeNull();
  });
});

describe("model breakdown", () => {
  it("reads cache hit, cost per priced million and a zero-filled trend", () => {
    const row = {
      ...model("m", 1_000_000, 4),
      input_tokens: 250_000,
      output_tokens: 250_000,
      cache_read_tokens: 500_000,
      unpriced_tokens: 200_000,
      days: [{ date: "2026-11-02", tokens: 9, estimated_cost: null }],
    };
    expect(cacheHit(row)).toBeCloseTo(500_000 / 750_000);
    expect(costPerMillion(row)).toBe(5);
    expect(costPerMillion(model("x", 10, null))).toBeNull();
    expect(cacheHit({ ...model("y", 0, null), output_tokens: 3 })).toBeNull();
    expect(modelTrend(row, ["2026-11-01", "2026-11-02"])).toEqual([0, 9]);
  });
});

describe("provider shares", () => {
  it("shares tokens across engines and drops an unpriced engine from a cost share", () => {
    const totals = usageTotals(
      [
        engine({ models: [model("a", 300, 3)], days: [{ date: "2026-11-01", tokens: 300, estimated_cost: 3 }] }),
        engine({ engine: "claude", models: [model("c", 100, null)], days: [{ date: "2026-11-01", tokens: 100, estimated_cost: null }] }),
      ],
      7,
      new Date("2026-11-02T00:00:00Z"),
    );
    expect(engineShares(totals.engines, "tokens").map((entry) => entry.share)).toEqual([0.75, 0.25]);
    expect(engineShares(totals.engines, "cost")).toEqual([{ engine: "codex", value: 3, share: 1 }]);
    expect(totals.engines[0]?.dailyCost.get("2026-11-01")).toBe(3);
    expect(totals.engines[1]?.dailyCost.size).toBe(0);
  });
});

describe("canonical usage providers and devices", () => {
  it("keeps the 12 canonical providers in order and appends deduplicated extras alphabetically", () => {
    expect(CANONICAL_USAGE_PROVIDERS.map((p) => p.id)).toEqual([
      "claude",
      "codex",
      "muse",
      "pi",
      "opencode",
      "cursor",
      "kiro",
      "fx",
      "acp",
      "antigravity",
      "grok",
      "gemini",
    ]);
    expect(defaultProviderLabel("opencode")).toBe("OpenCode");
    expect(defaultProviderLabel("custom-cli")).toBe("custom-cli");
    expect(
      orderedProviderIds([
        engine({ engine: "zed" }),
        engine({ engine: "claude" }),
        engine({ engine: "aider" }),
        engine({ engine: "zed" }),
      ]),
    ).toEqual([
      "claude",
      "codex",
      "muse",
      "pi",
      "opencode",
      "cursor",
      "kiro",
      "fx",
      "acp",
      "antigravity",
      "grok",
      "gemini",
      "aider",
      "zed",
    ]);
  });

  it("formats OS labels and sync ages", () => {
    expect(formatOsLabel("macos")).toBe("macOS");
    expect(formatOsLabel("windows")).toBe("Windows");
    expect(formatOsLabel("linux")).toBe("Linux");
    expect(formatOsLabel("freebsd")).toBe("Unknown");

    const now = Date.UTC(2026, 10, 10, 12, 0, 0);
    expect(formatSyncAge("not-a-date", now)).toBe("not-a-date");
    expect(formatSyncAge(new Date(now - 20_000).toISOString(), now)).toBe("Just now");
    expect(formatSyncAge(new Date(now - 15 * 60_000).toISOString(), now)).toBe("15m ago");
    expect(formatSyncAge(new Date(now - 3_600_000).toISOString(), now)).toBe("1 hour ago");
    expect(formatSyncAge(new Date(now - 5 * 3_600_000).toISOString(), now)).toBe("5 hours ago");
    expect(formatSyncAge(new Date(now - 47 * 3_600_000).toISOString(), now)).toBe("47 hours ago");
    expect(formatSyncAge(new Date(now - 48 * 3_600_000).toISOString(), now)).toBe("2 days ago");
  });

  it("computes device shares for tokens and priced cost", () => {
    const devices: DeviceUsageSummary[] = [
      { device_id: "mac", device_name: "Mac", os: "macos", is_self: true, scanned_at: "2026-11-10T12:00:00Z", total_tokens: 750, total_cost: 6, engines: ["claude"] },
      { device_id: "linux", device_name: "Linux", os: "linux", is_self: false, scanned_at: "2026-11-10T10:00:00Z", total_tokens: 250, total_cost: null, engines: ["codex"] },
    ];
    expect(deviceShares(devices, "tokens")).toEqual(new Map([["mac", 0.75], ["linux", 0.25]]));
    expect(deviceShares(devices, "cost")).toEqual(new Map([["mac", 1], ["linux", 0]]));
    expect(
      deviceShares(
        [{ ...devices[1]!, total_tokens: 0, total_cost: null }],
        "tokens",
      ),
    ).toEqual(new Map([["linux", 0]]));
  });
});

describe("cacheHitOf", () => {
  it("computes cache hit rate when cacheWrite is null (OpenAI & DeepSeek)", () => {
    expect(cacheHitOf(250, 750, null)).toBeCloseTo(0.75, 9);
    expect(cacheHitOf(100, 800, 100)).toBeCloseTo(0.8, 9);
    expect(cacheHitOf(0, 0, null)).toBeNull();
    expect(cacheHitOf(null, 750, null)).toBeNull();
    expect(cacheHitOf(250, null, null)).toBeNull();
  });
});

describe("usageSpendSummary", () => {
  const date = "2026-11-10";
  const now = new Date(date + "T12:00:00Z");
  const split = [
    { currency: "EUR", tokens: 100, estimated_cost: 48, reported_cost: null },
    { currency: " usd ", tokens: 100, estimated_cost: null, reported_cost: 4 },
  ];

  it("passes engine currencies to legacy models, tiers and days by component", () => {
    const day = { date, tokens: 100, estimated_cost: 48, reported_cost: 4 };
    const row = { ...model("a", 100, 48), reported_cost: 4, days: [day] };
    const report = engine({
      estimated_cost: 48, cost_currency: "EUR", reported_cost: 4, reported_currency: "USD",
      models: [row], days: [day],
    });
    const totals = usageTotals([report], 1, now);
    expect(totals.cost).toBe(4);
    expect(totals.tiers[0]?.cost).toBeNull();
    expect(totals.engines[0]?.dailyCost.get(date)).toBe(4);
    expect(usageSpendSummary([report], 1, now)).toMatchObject({ periodCost: 4, dailyCost: 4 });
  });

  it("does not reinterpret a foreign day as an unlabeled USD rollup", () => {
    const day = { date, tokens: 100, estimated_cost: 48, cost_currency: "EUR" };
    const report = engine({ estimated_cost: 48, days: [day] });
    expect(usageSpendSummary([report], 1, now)).toMatchObject({ periodCost: null, dailyCost: null });
  });

  it("excludes unlabeled model days when the engine splits estimates between currencies", () => {
    const day = { date, tokens: 100, estimated_cost: 48 };
    const report = engine({
      costs_by_currency: [split[0]!, { ...split[1]!, estimated_cost: 3, reported_cost: null }],
      models: [{ ...model("a", 100, 48), days: [day] }],
    });
    expect(usageSpendSummary([report], 1, now)).toMatchObject({ periodCost: 3, dailyCost: null });
  });

  it.each([
    ["", "", null],
    ["   ", "	", null],
    [" USD ", " ", 48],
    [" ", "USD", 4],
    ["USD", "USD", 52],
  ] as const)("checks daily estimate %j and charge %j labels independently", (cost_currency, reported_currency, expected) => {
    const report = engine({
      models: [{ ...model("eur", 100, 48), cost_currency: "EUR", reported_cost: 4, reported_currency: "EUR" }],
      days: [{ date, tokens: 100, estimated_cost: 48, cost_currency, reported_cost: 4, reported_currency }],
    });
    const daily = usageTotals([report], 1, now).engines[0]?.dailyCost;
    expect(daily?.get(date) ?? null).toBe(expected);
    expect(usageSpendSummary([report], 1, now).dailyCost).toBe(expected);
  });

  it.each([
    [null, 4, " ", "USD", 4],
    [48, null, "USD", "", 48],
    [48, 4, " ", "", 52],
  ] as const)("inherits only components present in a USD split (%j estimated, %j reported)", (estimate, charge, cost_currency, reported_currency, expected) => {
    const report = engine({
      cost_currency: " ", reported_currency: "",
      costs_by_currency: [{ currency: "USD", tokens: 100, estimated_cost: estimate, reported_cost: charge }],
      models: [{ ...model("eur", 100, 48), cost_currency: "EUR", reported_cost: 4, reported_currency: "EUR" }],
      days: [{ date, tokens: 100, estimated_cost: 48, cost_currency, reported_cost: 4, reported_currency }],
    });
    expect(usageTotals([report], 1, now).engines[0]?.dailyCost.get(date)).toBe(expected);
    expect(usageSpendSummary([report], 1, now)).toMatchObject({ periodCost: expected, dailyCost: expected });
  });

  it("does not extend one USD day to unlabeled days with foreign model evidence", () => {
    const day = { date, tokens: 100, estimated_cost: 48 };
    const report = engine({
      models: [{ ...model("eur", 100, 48), cost_currency: "EUR" }],
      days: [day, { ...day, date: "2026-11-09", estimated_cost: 3, cost_currency: "USD" }],
    });
    const costs = usageTotals([report], 2, now).engines[0]?.dailyCost;
    expect(costs?.has(date)).toBe(false);
    expect(costs?.get("2026-11-09")).toBe(3);
  });

  it("keeps the USD component once across provider, model, tier and daily rollups", () => {
    const daily = { date, tokens: 200, estimated_cost: 48, cost_currency: "EUR", reported_cost: 4, reported_currency: "USD" };
    const mixed = {
      ...model("mixed", 200, 48), cost_currency: "EUR", reported_cost: 4, reported_currency: "USD",
      costs_by_currency: split, days: [daily],
      tiers: [{ tier: "standard", tokens: 200, estimated_cost: 48, reported_cost: 4 }],
    };
    const report = engine({ models: [mixed], days: [daily], costs_by_currency: split });
    const totals = usageTotals([report], 30, now);
    expect(totals.cost).toBe(4);
    expect(totals.costSplit).toBeNull();
    expect(totals.tiers[0]?.cost).toBe(4);
    expect(totals.engines[0]?.dailyCost.get(date)).toBe(4);
    expect(costPerMillion(mixed)).toBeNull();
    expect(usageSpendSummary([report], 30, now)).toMatchObject({
      periodCost: 4, dailyCost: 4, totalTokens: 200, otherCurrencies: true,
    });
  });

  it("recovers missing mixed-currency day totals from model days without adding a rollup twice", () => {
    const usd = { ...model("a", 100, 3), days: [{ date, tokens: 100, estimated_cost: 3 }] };
    const eur = { ...model("b", 100, 48), cost_currency: "EUR", days: [{ date, tokens: 100, estimated_cost: 48 }] };
    const report = engine({ models: [usd, eur], days: [{ date, tokens: 200, estimated_cost: null }] });
    expect(usageSpendSummary([report], 1, now)).toMatchObject({ periodCost: 3, dailyCost: 3 });
  });

  it("keeps foreign prices out of unpriced counts and unlabelled daily USD totals", () => {
    const eur = { ...model("eur", 200, 48), cost_currency: "EUR" };
    const report = engine({ models: [eur], days: [{ date, tokens: 200, estimated_cost: 48 }] });
    const totals = usageTotals([report], 1, now);
    expect(totals.unpriced).toBe(false);
    expect(totals.tiers[0]).toMatchObject({ cost: null, unpricedTokens: 0 });
    expect(totals.engines[0]?.dailyCost.has(date)).toBe(false);
    expect(usageSpendSummary([report], 1, now)).toMatchObject({ periodCost: null, dailyCost: null });
  });

  it("respects explicit currencies on older daily and provider-only payloads", () => {
    const daily = engine({ days: [{ date, tokens: 100, estimated_cost: 12, cost_currency: "GBP", reported_cost: 0 }] });
    const other = engine({ engine: "pi", reported_cost: 7, reported_currency: "EUR" });
    expect(usageSpendSummary([daily, other], 1, now)).toMatchObject({ periodCost: 0, dailyCost: 0, otherCurrencies: true });
    const foreign = engine({ estimated_cost: 48, costs_by_currency: split.slice(0, 1) });
    expect(usageSpendSummary([foreign], 1, now)).toMatchObject({ periodCost: null, dailyCost: null });
  });

  it("matches usageTotals across priced models, disjoint reported + estimated costs, and unpriced providers", () => {
    const today = new Date("2026-11-10T12:00:00Z");
    const reports: EngineUsage[] = [
      {
        engine: "claude",
        status: "scanned",
        files_scanned: 2,
        files_skipped: 0,
        history_path: "~/.claude",
        models: [
          {
            model: "claude-opus",
            input_tokens: 500_000,
            output_tokens: 100_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost: 9.5,
            cost_split: null,
            tiers: [],
            unpriced_tokens: 0,
            days: [{ date: "2026-11-10", tokens: 600_000, estimated_cost: 3.0 }],
          },
        ],
        days: [
          { date: "2026-11-09", tokens: 300_000, estimated_cost: 6.5 },
          { date: "2026-11-10", tokens: 300_000, estimated_cost: 3.0 },
        ],
      },
      {
        engine: "codex",
        status: "scanned",
        files_scanned: 1,
        files_skipped: 0,
        history_path: "~/.codex",
        models: [
          {
            model: "gpt-5.2-codex",
            input_tokens: 200_000,
            output_tokens: 50_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost: 1.5,
            reported_cost: 2.1,
            cost_split: null,
            tiers: [],
            unpriced_tokens: 0,
            days: [{ date: "2026-11-10", tokens: 250_000, estimated_cost: 1.5, reported_cost: 2.1 }],
          },
        ],
        days: [{ date: "2026-11-10", tokens: 250_000, estimated_cost: 1.5, reported_cost: 2.1 }],
      },
      {
        engine: "cursor",
        status: "scanned",
        files_scanned: 1,
        files_skipped: 0,
        history_path: "~/.cursor",
        models: [
          {
            model: "cursor-fast",
            input_tokens: 400_000,
            output_tokens: 250_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost: null,
            cost_split: null,
            tiers: [],
            unpriced_tokens: 650_000,
            days: [{ date: "2026-11-10", tokens: 650_000, estimated_cost: null }],
          },
        ],
        days: [{ date: "2026-11-10", tokens: 650_000, estimated_cost: null }],
      },
    ];

    const totals = usageTotals(reports, 30, today);
    const spend = usageSpendSummary(reports, 30, today);
    expect(spend.periodCost).toBeCloseTo(totals.cost ?? 0, 6);
    expect(spend.periodCost).toBeCloseTo(13.1, 6);
    expect(spend.dailyCost).toBeCloseTo(6.6, 6);
    expect(spend.totalTokens).toBe(totals.tokens);
    expect(spend.byProvider.find((p) => p.id === "claude")?.cost).toBeCloseTo(9.5, 6);
    expect(spend.byProvider.find((p) => p.id === "codex")?.cost).toBeCloseTo(3.6, 6);
    expect(spend.byProvider.find((p) => p.id === "cursor")).toMatchObject({ cost: null, unpriced: true });
  });

  it("keeps explicit JSON null costs unpriced instead of $0.00 and sorts fallback providers by tokens descending", () => {
    const today = new Date("2026-11-10T12:00:00Z");
    const reports: EngineUsage[] = [
      {
        engine: "pi",
        status: "scanned",
        files_scanned: 1,
        files_skipped: 0,
        history_path: "~/.pi",
        estimated_cost: null as unknown as undefined,
        reported_cost: null as unknown as undefined,
        models: [
          {
            model: "pi-default",
            input_tokens: 100_000,
            output_tokens: 50_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost: null,
            reported_cost: null as unknown as undefined,
            cost_split: null,
            tiers: [],
            unpriced_tokens: 150_000,
            days: [{ date: "2026-11-10", tokens: 150_000, estimated_cost: null, reported_cost: null as unknown as undefined }],
          },
        ],
        days: [{ date: "2026-11-10", tokens: 150_000, estimated_cost: null, reported_cost: null as unknown as undefined }],
      },
      {
        engine: "cursor",
        status: "scanned",
        files_scanned: 1,
        files_skipped: 0,
        history_path: "~/.cursor",
        estimated_cost: null as unknown as undefined,
        reported_cost: null as unknown as undefined,
        models: [],
        days: [{ date: "2026-11-10", tokens: 500_000, estimated_cost: null, reported_cost: null as unknown as undefined }],
      },
    ];

    const spend = usageSpendSummary(reports, 30, today);
    expect(spend.periodCost).toBeNull();
    expect(spend.dailyCost).toBeNull();
    expect(spend.byProvider.map((p) => p.id)).toEqual(["cursor", "pi"]);
    expect(spend.byProvider[0]).toMatchObject({ id: "cursor", tokens: 500_000, cost: null, unpriced: true });
    expect(spend.byProvider[1]).toMatchObject({ id: "pi", tokens: 150_000, cost: null, unpriced: true });
  });
});
