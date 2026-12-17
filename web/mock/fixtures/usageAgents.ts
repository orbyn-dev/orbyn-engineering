/** mock-fixture: per-agent usage totals for the dev mock and tests. Never shipped. */
import type { AgentUsage, AgentUsagePage } from "../../src/api/types.ts";

const agent = (over: Partial<AgentUsage> & Pick<AgentUsage, "agent" | "engine" | "account" | "steps" | "tokens" | "input_tokens" | "output_tokens" | "cache_read_tokens" | "cache_write_tokens" | "models">): AgentUsage => ({
  threads: 1,
  turns: 1,
  reasoning_tokens: 0,
  unknown_tokens: 0,
  unpriced_tokens: 0,
  estimated_cost: null,
  reported_cost: null,
  cost_currency: null,
  reported_currency: null,
  costs_by_currency: [],
  coverage: [],
  ...over,
});

const scopeNote = "Per-agent totals cover effective local request rows only; aggregated local history, stored run usage without request rows, and account statements are not attributed to an agent.";

const defaultPage = (): AgentUsagePage => ({
  agents: [
    agent({
      agent: "Chief of Staff", engine: "claude", account: "claude-work, claude-personal",
      steps: 2, turns: 2, threads: 1,
      tokens: 5_750_000, input_tokens: 420_000, output_tokens: 290_000, cache_read_tokens: 5_000_000, cache_write_tokens: 40_000,
      estimated_cost: 9.5, cost_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 5_750_000, estimated_cost: 9.5, reported_cost: null }],
      models: ["claude-sonnet", "claude-opus"],
    }),
    agent({
      agent: "U2 · Builder", engine: "codex", account: "codex, linux-ws",
      steps: 2, turns: 2, threads: 1,
      tokens: 4_200_000, input_tokens: 800_000, output_tokens: 400_000, cache_read_tokens: 3_000_000, cache_write_tokens: 0,
      estimated_cost: 4.9, cost_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 4_200_000, estimated_cost: 4.9, reported_cost: null }],
      models: ["gpt-5.2-codex"],
    }),
    agent({
      agent: "U4 · Researcher", engine: "opencode, pi", account: "opencode, pi",
      steps: 2, turns: 2, threads: 1,
      tokens: 1_550_000, input_tokens: 900_000, output_tokens: 450_000, cache_read_tokens: 200_000, cache_write_tokens: 0,
      unpriced_tokens: 450_000,
      estimated_cost: 0.9, cost_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 1_100_000, estimated_cost: 0.9, reported_cost: null }],
      models: ["qwen-coder", "pi-default"],
    }),
    agent({
      agent: null, engine: "cursor, grok", account: "cursor, grok",
      steps: 2, turns: null, threads: null,
      tokens: 1_550_000, input_tokens: 900_000, output_tokens: 650_000, cache_read_tokens: 0, cache_write_tokens: 0,
      unpriced_tokens: 650_000,
      estimated_cost: 1.35, cost_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 900_000, estimated_cost: 1.35, reported_cost: null }],
      models: ["cursor-fast", "grok-3"],
      coverage: ["2 counted requests have no run or thread attribution; turns and threads stay Unknown."],
    }),
  ],
  coverage: [
    scopeNote,
    "2 requests have no bot identity and are shown as Unattributed, never folded into a bot.",
  ],
});

const richPage = (): AgentUsagePage => ({
  agents: [
    agent({
      agent: "Chief of Staff", engine: "claude", account: "claude-work",
      steps: 4, turns: 2, threads: 1,
      tokens: 1_200_000, input_tokens: 300_000, output_tokens: 100_000, cache_read_tokens: 700_000, cache_write_tokens: 100_000, reasoning_tokens: 20_000,
      estimated_cost: 1.2, reported_cost: 1.05, cost_currency: "USD", reported_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 1_200_000, estimated_cost: 1.2, reported_cost: 1.05 }],
      models: ["claude-sonnet-4-5", "claude-opus-4-1", "claude-haiku-4-5", "claude-sonnet-4-6"],
    }),
    agent({
      agent: "U2 · Builder", engine: "claude", account: "claude-personal",
      steps: 3, turns: 1, threads: 1,
      tokens: 500_000, input_tokens: 200_000, output_tokens: 50_000, cache_read_tokens: 250_000, cache_write_tokens: 0,
      estimated_cost: 0.42, cost_currency: "EUR",
      costs_by_currency: [{ currency: "EUR", tokens: 500_000, estimated_cost: 0.42, reported_cost: null }],
      models: ["claude-opus-4-1"],
    }),
    agent({
      agent: "U4 · Researcher", engine: "opencode", account: "opencode",
      steps: 1, turns: 1, threads: 1,
      tokens: 50_000, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
      unknown_tokens: 50_000, unpriced_tokens: 50_000, models: [],
      coverage: ["50,000 tokens reported without a token-type split are counted in totals but not as input and cannot be priced from a rate card."],
    }),
    agent({
      agent: "U1 · Triage", engine: "claude", account: "claude",
      steps: 1, turns: null, threads: null,
      tokens: 10, input_tokens: 10, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
      estimated_cost: 0, reported_cost: 0, cost_currency: "USD", reported_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 10, estimated_cost: 0, reported_cost: 0 }],
      models: ["claude-haiku-4-5"],
      coverage: ["1 counted request has no run or thread attribution; turns and threads stay Unknown."],
    }),
    agent({
      agent: "U5 · Reviewer", engine: "codex", account: "codex",
      steps: 1, turns: 1, threads: 1,
      tokens: 10, input_tokens: 10, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
      models: ["gpt-5.2-codex"],
    }),
    agent({
      agent: null, engine: "codex", account: "codex",
      steps: 2, turns: null, threads: null,
      tokens: 75_000, input_tokens: 75_000, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
      unpriced_tokens: 75_000, models: ["gpt-5.2-codex"],
      coverage: ["2 counted requests have no run or thread attribution; turns and threads stay Unknown."],
    }),
  ],
  coverage: [
    scopeNote,
    "2 request rows already counted under a parent, local history, or account billing are not added to any agent.",
    "2 requests have no bot identity and are shown as Unattributed, never folded into a bot.",
  ],
});

/** `/api/usage/agents`: default values sum to the default report's 13,050,000 tokens; `usage-agents` is the rich-state scenario. */
export const usageAgentPage = (scenario: string, _nowIso: string, engine?: string): AgentUsagePage => {
  const page =
    scenario === "usage-agents"
      ? richPage()
      : scenario === "default"
        ? defaultPage()
        : { agents: [], coverage: [scopeNote, "No agent rows are mocked for this scenario; only the default and usage-agents scenarios carry agent fixtures."] };
  const only = engine?.trim();
  if (!only) return page;
  const agents = page.agents.filter((row) => row.engine.split(", ").includes(only));
  const hasUnattributed = agents.some((row) => row.agent === null);
  return {
    agents,
    coverage: page.coverage.filter((note) => hasUnattributed || !note.includes("no bot identity")),
  };
};