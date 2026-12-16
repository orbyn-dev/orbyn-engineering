import type { EngineUsage } from "../../src/api/types.ts";

/** Account rows for the mock fixtures: tokens match input + output + cache read + write; cost is one USD estimate or unpriced. */
export type MockAccount = NonNullable<EngineUsage["accounts"]>[number];

/** One account row for the mock: tokens match input + output + cache read + write; cost is one USD estimate or unpriced. */
export const accountUsage = (
  account: string,
  modelName: string,
  input: number,
  output: number,
  cached: number,
  cacheWrite: number,
  cost: number | null,
): MockAccount => {
  const tokens = input + output + cached + cacheWrite;
  return {
    account,
    tokens,
    input_tokens: input,
    output_tokens: output,
    cache_read_tokens: cached,
    cache_write_tokens: cacheWrite,
    reasoning_tokens: 0,
    unknown_tokens: 0,
    unpriced_tokens: cost === null ? tokens : 0,
    estimated_cost: cost,
    reported_cost: null,
    cost_currency: cost === null ? null : "USD",
    reported_currency: null,
    costs_by_currency: cost === null ? [] : [{ currency: "USD", tokens, estimated_cost: cost, reported_cost: null }],
    models: [modelName],
    coverage: [],
  };
};

/** Merge account rows from multiple devices by alias, adding tokens/costs and keeping model/coverage lists unique. */
export const combineAccounts = (lists: Array<MockAccount[] | undefined>): MockAccount[] => {
  const by = new Map<string, MockAccount>();
  for (const list of lists) {
    for (const item of list ?? []) {
      const prev = by.get(item.account);
      if (!prev) {
        by.set(item.account, { ...item, costs_by_currency: item.costs_by_currency.map((line) => ({ ...line })), models: [...item.models], coverage: [...item.coverage] });
        continue;
      }
      prev.tokens += item.tokens;
      prev.input_tokens += item.input_tokens;
      prev.output_tokens += item.output_tokens;
      prev.cache_read_tokens += item.cache_read_tokens;
      prev.cache_write_tokens += item.cache_write_tokens;
      prev.reasoning_tokens += item.reasoning_tokens;
      prev.unknown_tokens += item.unknown_tokens;
      prev.unpriced_tokens += item.unpriced_tokens;
      for (const line of item.costs_by_currency) {
        const existing = prev.costs_by_currency.find((entry) => entry.currency === line.currency);
        if (!existing) {
          prev.costs_by_currency.push({ ...line });
          continue;
        }
        existing.tokens += line.tokens;
        if (line.estimated_cost !== null) existing.estimated_cost = (existing.estimated_cost ?? 0) + line.estimated_cost;
        if (line.reported_cost !== null) existing.reported_cost = (existing.reported_cost ?? 0) + line.reported_cost;
      }
      if (item.estimated_cost !== null) prev.estimated_cost = (prev.estimated_cost ?? 0) + item.estimated_cost;
      if (item.reported_cost !== null) prev.reported_cost = (prev.reported_cost ?? 0) + item.reported_cost;
      prev.models = [...new Set([...prev.models, ...item.models])];
      prev.coverage = [...new Set([...prev.coverage, ...item.coverage])];
    }
  }
  return [...by.values()];
};
