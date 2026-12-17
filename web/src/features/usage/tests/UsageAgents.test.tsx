import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { AgentUsage, AgentUsagePage } from "../../../api/types";
import type { ApiFailure } from "../api";
import { UsageAgents } from "../agents/UsageAgents";
import { UsagePage } from "../UsagePage";
import { createFakeUsageServer, type FakeUsageServer } from "../support/fakeUsageServer";
import { day, engine, model, usageReport } from "../support/usageTestData";

let server: FakeUsageServer;
beforeEach(() => {
  window.localStorage.removeItem("orbyn.usage.v1");
  server = createFakeUsageServer();
});

const scopeNote = "Per-agent totals cover effective local request rows only; aggregated local history, stored run usage without request rows, and account statements are not attributed to an agent.";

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

const richPage: AgentUsagePage = {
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
};

const nameOf = (engine: string) => (engine === "claude" ? "Claude" : engine === "codex" ? "Codex" : engine === "opencode" ? "OpenCode" : engine);
const renderAgents = (over: Partial<Parameters<typeof UsageAgents>[0]> = {}) =>
  render(
    <UsageAgents
      page={richPage}
      pending={false}
      error={null}
      local
      only={null}
      nameOf={nameOf}
      onRetry={() => undefined}
      {...over}
    />,
  );

it("shows per-agent totals with unattributed last, EUR/USD, $0.00, Unavailable and unknown activity", () => {
  renderAgents();
  const section = screen.getByRole("region", { name: "By agent" });
  expect(within(section).getByRole("heading", { level: 2, name: "By agent" })).toBeVisible();
  expect(section).toHaveTextContent("Agents 5");
  expect(section).toHaveTextContent("Unattributed 2 requests");
  expect(section).toHaveTextContent("Currencies EUR, USD");
  expect(section).toHaveTextContent("Coverage notes 6");
  const table = within(section).getByRole("table", { name: "Usage by agent" });
  const rows = within(table).getAllByRole("row").slice(1);
  expect(rows.map((row) => row.getAttribute("data-agent"))).toEqual([
    "Chief of Staff",
    "U2 · Builder",
    "U4 · Researcher",
    "U1 · Triage",
    "U5 · Reviewer",
    "",
  ]);
  expect(rows.at(-1)).toHaveAttribute("data-unattributed", "true");

  const chief = rows[0]!;
  expect(within(chief).getByText("Chief of Staff")).toBeVisible();
  expect(within(chief).getByText("Claude · claude-work")).toBeVisible();
  expect(within(chief).getByText("1,200,000")).toBeVisible();
  expect(within(chief).getByText("Input 300,000 · Output 100,000")).toBeVisible();
  expect(within(chief).getByText(/20,000 reasoning · included in output, not added again/)).toBeVisible();
  expect(within(chief).getByText("700,000 read")).toBeVisible();
  expect(within(chief).getByText("63.64% hit · 100,000 write")).toBeVisible();
  expect(within(chief).getByText("$1.05")).toBeVisible();
  expect(within(chief).getByText("Reported · USD")).toBeVisible();
  expect(within(chief).getByText("$1.20")).toBeVisible();
  expect(within(chief).getByText("Estimated · USD")).toBeVisible();
  expect(within(chief).getByText("4 steps")).toBeVisible();
  expect(within(chief).getByText("2 turns · 1 thread")).toBeVisible();
  expect(within(chief).getByText("4 models")).toBeVisible();
  expect(within(chief).getByText("claude-sonnet-4-5, claude-opus-4-1, claude-haiku-4-5 +1 more")).toBeVisible();
  expect(within(chief).getByText("No caveat")).toBeVisible();

  const builder = rows[1]!;
  expect(within(builder).getByText("U2 · Builder")).toBeVisible();
  expect(within(builder).getByText("€0.42")).toBeVisible();
  expect(within(builder).getByText("Estimated · EUR")).toBeVisible();
  expect(within(builder).queryByText(/Reported/)).toBeNull();
  expect(within(builder).queryByText(/\$/)).toBeNull();
  expect(within(builder).getByText("3 steps")).toBeVisible();
  expect(within(builder).getByText("1 turn · 1 thread")).toBeVisible();

  const researcher = rows[2]!;
  expect(within(researcher).getByText("50,000 tokens with an unknown split · counted in total, not in input")).toBeVisible();
  expect(within(researcher).getByText("Unpriced")).toBeVisible();
  expect(within(researcher).getByText("50,000 tokens with no rate or reported charge")).toBeVisible();
  expect(within(researcher).getByText("Cache hit Unknown")).toBeVisible();
  expect(within(researcher).getByText("Unavailable")).toBeVisible();
  expect(within(researcher).getByText("no model attribution")).toBeVisible();
  expect(within(researcher).getByText("Coverage")).toBeVisible();
  expect(within(researcher).getByText(/50,000 tokens reported without a token-type split/)).toBeVisible();

  const triage = rows[3]!;
  expect(within(triage).getAllByText("$0.00")).toHaveLength(2);
  expect(within(triage).getByText("Reported · USD")).toBeVisible();
  expect(within(triage).getByText("Estimated · USD")).toBeVisible();
  expect(within(triage).queryByText("Unpriced")).toBeNull();
  expect(within(triage).getByText("1 step")).toBeVisible();
  expect(within(triage).getByText("Turns/threads Unknown")).toBeVisible();
  expect(within(triage).getByText(/1 counted request has no run or thread attribution/)).toBeVisible();

  const reviewer = rows[4]!;
  expect(within(reviewer).getByText("Unavailable")).toBeVisible();
  expect(within(reviewer).getByText("No rate card or reported charge in this window")).toBeVisible();
  expect(within(reviewer).queryByText("Unpriced")).toBeNull();
  expect(within(reviewer).queryByText("$0.00")).toBeNull();
  expect(within(reviewer).getByText("1 turn · 1 thread")).toBeVisible();
  expect(within(reviewer).getByText("No caveat")).toBeVisible();

  const unattributed = rows[5]!;
  expect(within(unattributed).getByText("Unattributed")).toBeVisible();
  expect(within(unattributed).getByText("No bot identity · kept separate")).toBeVisible();
  expect(within(unattributed).getByText("75,000")).toBeVisible();
  expect(within(unattributed).getByText("Unpriced")).toBeVisible();
  expect(within(unattributed).getByText("2 steps")).toBeVisible();
  expect(within(unattributed).getByText("Turns/threads Unknown")).toBeVisible();
  expect(within(unattributed).getByText("gpt-5.2-codex")).toBeVisible();
  expect(within(unattributed).getByText(/2 counted requests have no run or thread attribution/)).toBeVisible();

  // Page coverage stays separate from per-agent coverage; all six notes are listed once.
  expect(within(section).getByText(scopeNote)).toBeVisible();
  expect(within(section).getByText(/2 request rows already counted under a parent, local history, or account billing/)).toBeVisible();
  expect(within(section).getByText(/2 requests have no bot identity and are shown as Unattributed/)).toBeVisible();
  expect(within(section).getByText("How agent totals are counted")).toBeVisible();
  expect(within(section).getByText(/Aggregated local history and stored run usage without request rows have no agent attribution\./)).toBeVisible();
});

it("keeps the empty, local-only and error states honest without zeros", async () => {
  const onRetry = vi.fn();
  const emptyPage: AgentUsagePage = { agents: [], coverage: [scopeNote] };
  const { rerender } = render(
    <UsageAgents page={emptyPage} pending={false} error={null} local only={null} nameOf={nameOf} onRetry={onRetry} />,
  );
  expect(screen.getByText(/No agent-attributed local request rows in this window\. Unattributed requests would appear in their own row\./)).toBeVisible();
  expect(screen.queryByRole("table", { name: "Usage by agent" })).toBeNull();
  expect(screen.getByText(scopeNote)).toBeVisible();

  rerender(<UsageAgents page={null} pending={false} error={null} local={false} only={null} nameOf={nameOf} onRetry={onRetry} />);
  expect(screen.getByText("Agent usage is local")).toBeVisible();
  expect(screen.getByText(/A peer's snapshot has no bot attribution/)).toBeVisible();
  expect(screen.queryByRole("table", { name: "Usage by agent" })).toBeNull();

  const failure = { code: "unavailable", message: "Agent usage service unavailable." } as ApiFailure;
  rerender(<UsageAgents page={null} pending={false} error={failure} local only={null} nameOf={nameOf} onRetry={onRetry} />);
  expect(screen.getByText("Couldn't load agent usage")).toBeVisible();
  expect(screen.queryByRole("table", { name: "Usage by agent" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(onRetry).toHaveBeenCalledTimes(1);
});

it("renders the By agent section inside Tokens only and fetches the selected provider", async () => {
  server.setUsage(usageReport([engine({ models: [model()], days: [day(1200)] })]));
  server.setAgents(richPage);
  render(<UsagePage />);
  const section = await screen.findByRole("region", { name: "By agent" });
  expect(await within(section).findByText("Chief of Staff")).toBeVisible();
  expect(within(section).getByRole("row", { name: /Unattributed/ })).toBeVisible();
  expect(screen.getByRole("button", { name: "By agent" })).toBeVisible();
  expect(server.agentCalls.at(-1)).toEqual({ days: 30, engine: undefined, signal: expect.any(AbortSignal) });

  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage · Cost" })).toBeVisible();
  expect(screen.queryByRole("region", { name: "By agent" })).toBeNull();

  await userEvent.click(screen.getByRole("tab", { name: "Tokens" }));
  expect(await screen.findByRole("region", { name: "By agent" })).toBeVisible();
  expect(server.agentCalls.length).toBeGreaterThanOrEqual(2);
});