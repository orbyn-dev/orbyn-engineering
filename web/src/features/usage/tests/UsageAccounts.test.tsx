import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { UsageAccounts } from "../UsageView";
import { UsagePage } from "../UsagePage";
import { createFakeUsageServer, type FakeUsageServer } from "../support/fakeUsageServer";
import { account, engine, requestRow, page, usageReport, usd } from "../support/usageTestData";

const names: Record<string, string> = { claude: "Claude Code", codex: "Codex" };
const nameOf = (id: string) => names[id] ?? id;
const rowOf = (root: HTMLElement, accountId: string) => {
  const row = root.querySelector(`tr[data-account="${accountId}"]`);
  if (!(row instanceof HTMLElement)) throw new Error(`no account row ${accountId}`);
  return row;
};

const richReport = () => usageReport([
  engine({
    engine: "claude",
    coverage: ["Two legacy rows carry unavailable attribution."],
    accounts: [
      account({
        account: "claude-work", tokens: 1_200_000, input_tokens: 300_000, output_tokens: 100_000,
        cache_read_tokens: 700_000, cache_write_tokens: 100_000, reasoning_tokens: 20_000,
        estimated_cost: 1.2, reported_cost: 1.05, cost_currency: "USD", reported_currency: "USD",
        costs_by_currency: [usd(1.2, 1.05, 1_200_000)],
        models: ["claude-sonnet-4-5", "claude-opus-4-1", "claude-haiku-4-5", "claude-sonnet-4-6"],
        coverage: ["Account rate card version changed mid-window."],
      }),
      account({
        account: "claude-personal", tokens: 500_000, input_tokens: 200_000, output_tokens: 50_000,
        cache_read_tokens: 250_000, estimated_cost: 0.42, cost_currency: "EUR",
        costs_by_currency: [{ currency: "EUR", tokens: 500_000, estimated_cost: 0.42, reported_cost: null }],
        models: ["claude-opus-4-1"],
      }),
      account({
        account: "claude-legacy", tokens: 50_000, unknown_tokens: 50_000, unpriced_tokens: 50_000,
        models: [],
      }),
      account({
        account: "claude-bonus", tokens: 0, estimated_cost: 0, reported_cost: 0,
        cost_currency: "USD", reported_currency: "USD", costs_by_currency: [usd(0, 0, 0)],
        models: ["claude-haiku-4-5"],
      }),
      account({
        account: "claude-dormant", tokens: 0, models: ["claude-sonnet-4-5"],
      }),
    ],
  }),
  engine({
    engine: "codex",
    accounts: [
      account({
        account: "codex", tokens: 1_400_000, input_tokens: 400_000, output_tokens: 200_000,
        cache_read_tokens: 800_000, estimated_cost: 2.1, cost_currency: "USD",
        costs_by_currency: [usd(2.1, null, 1_400_000)], models: ["gpt-5.2-codex"],
      }),
      account({
        account: "linux-ws", tokens: 900_000, input_tokens: 300_000, output_tokens: 100_000,
        cache_read_tokens: 500_000, unpriced_tokens: 900_000, models: ["gpt-5.2-codex"],
        coverage: ["No price sheet for this account."],
      }),
    ],
  }),
]);

it("groups accounts by engine family with tokens, cache, cost, models and coverage", async () => {
  render(<UsageAccounts report={richReport()} only={null} nameOf={nameOf} />);
  expect(screen.getByRole("heading", { name: "Accounts" })).toBeVisible();
  const strip = document.querySelector(".usage-summary-strip");
  expect(strip).toHaveTextContent("Families 2");
  expect(strip).toHaveTextContent("Accounts 7");
  expect(strip).toHaveTextContent("Currencies EUR, USD");
  expect(strip).toHaveTextContent("Coverage notes 3");

  const claude = screen.getByRole("table", { name: "Accounts for Claude Code" });
  expect(screen.getByText("1,750,000 tokens · 5 accounts · 4 models")).toBeVisible();
  const work = rowOf(claude, "claude-work");
  expect(work).toHaveTextContent("claude-work");
  expect(work).toHaveTextContent("1,200,000");
  expect(work).toHaveTextContent("Input 300,000 · Output 100,000");
  expect(work).toHaveTextContent("20,000 reasoning · included in output, not added again");
  expect(work).toHaveTextContent("700,000 read");
  expect(work).toHaveTextContent("63.64% hit · 100,000 write");
  expect(work).toHaveTextContent("$1.05");
  expect(work).toHaveTextContent("Reported · USD");
  expect(work).toHaveTextContent("$1.20");
  expect(work).toHaveTextContent("Estimated · USD");
  expect(work).toHaveTextContent("4 models");
  expect(work).toHaveTextContent("claude-sonnet-4-5, claude-opus-4-1, claude-haiku-4-5 +1 more");
  expect(within(work).getByTitle("claude-sonnet-4-5, claude-opus-4-1, claude-haiku-4-5, claude-sonnet-4-6")).toBeInTheDocument();
  expect(work).toHaveTextContent("Coverage");
  expect(work).toHaveTextContent("Account rate card version changed mid-window.");

  const personal = rowOf(claude, "claude-personal");
  expect(personal).toHaveTextContent("€0.42");
  expect(personal).toHaveTextContent("Estimated · EUR");
  expect(personal).toHaveTextContent("Engine notes");
  expect(personal).toHaveTextContent("1 engine note · see Coverage & partial history");
  expect(personal).not.toHaveTextContent("$");

  const legacy = rowOf(claude, "claude-legacy");
  expect(legacy).toHaveTextContent("50,000 tokens with an unknown split · counted in total, not in input");
  expect(legacy).toHaveTextContent("Cache hit Unknown");
  expect(legacy).toHaveTextContent("Unpriced");
  expect(legacy).toHaveTextContent("50,000 tokens with no rate or reported charge");
  expect(legacy).toHaveTextContent("Unavailable");
  expect(legacy).toHaveTextContent("no model attribution");

  const bonus = rowOf(claude, "claude-bonus");
  expect(bonus).toHaveTextContent("$0.00");
  expect(bonus).toHaveTextContent("Reported · USD");
  expect(bonus).toHaveTextContent("Estimated · USD");
  expect(bonus).not.toHaveTextContent("Unpriced");

  // The fifth account folds until asked for; the zero-cost and Unavailable rows stay honest.
  expect(claude.querySelector('tr[data-account="claude-dormant"]')).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Show all 5 accounts" }));
  const dormant = rowOf(claude, "claude-dormant");
  expect(dormant).toHaveTextContent("Unavailable");
  expect(dormant).toHaveTextContent("No rate card or reported charge in this window");
  expect(screen.getByRole("button", { name: "Show fewer accounts" })).toHaveAttribute("aria-expanded", "true");
  await userEvent.click(screen.getByRole("button", { name: "Show fewer accounts" }));
  expect(claude.querySelector('tr[data-account="claude-dormant"]')).toBeNull();

  const codex = screen.getByRole("table", { name: "Accounts for Codex" });
  expect(screen.getByText("2,300,000 tokens · 2 accounts · 1 model")).toBeVisible();
  expect(rowOf(codex, "codex")).toHaveTextContent("$2.10");
  expect(rowOf(codex, "codex")).toHaveTextContent("Estimated · USD");
  expect(rowOf(codex, "linux-ws")).toHaveTextContent("Unpriced");
  expect(rowOf(codex, "linux-ws")).toHaveTextContent("No price sheet for this account.");
});

it("reports an honest empty scope instead of inventing account rows", () => {
  const { rerender } = render(<UsageAccounts report={usageReport([])} only={null} nameOf={nameOf} />);
  expect(screen.getByText(/No account breakdown is reported for this scope/)).toBeVisible();
  expect(screen.queryByRole("table")).toBeNull();

  rerender(<UsageAccounts report={usageReport([engine({ models: [] })])} only={null} nameOf={nameOf} />);
  expect(screen.getByText(/No account breakdown is reported for this scope/)).toBeVisible();
  expect(screen.queryByRole("table")).toBeNull();

  rerender(<UsageAccounts report={richReport()} only="codex" nameOf={nameOf} />);
  expect(screen.getByRole("heading", { name: "Codex" })).toBeVisible();
  expect(screen.queryByRole("table", { name: "Accounts for Claude Code" })).toBeNull();
  expect(screen.getByRole("table", { name: "Accounts for Codex" })).toBeVisible();
});

it("shows an engine with no account breakdown beside engines that have one", () => {
  const report = usageReport([
    engine({ engine: "claude", accounts: [] }),
    engine({ engine: "codex", accounts: [account({ account: "codex", tokens: 10, models: ["m"] })] }),
  ]);
  render(<UsageAccounts report={report} only={null} nameOf={nameOf} />);
  expect(screen.getByText("No account breakdown is reported for this engine.")).toBeVisible();
  expect(screen.getByRole("table", { name: "Accounts for Codex" })).toBeVisible();
  const strip = document.querySelector(".usage-summary-strip");
  expect(strip).toHaveTextContent("Families 2");
  expect(strip).toHaveTextContent("Accounts 1");
});

let server: FakeUsageServer;
beforeEach(() => {
  window.localStorage.removeItem("orbyn.usage.v1");
  server = createFakeUsageServer();
});

it("renders inside the Tokens overview and not on Cost", async () => {
  server.setUsage(usageReport([
    engine({
      engine: "claude",
      models: [
        { model: "claude-sonnet-4-5", input_tokens: 600, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, estimated_cost: null, cost_split: null, tiers: [{ tier: "standard", tokens: 600, estimated_cost: null }], unpriced_tokens: 600, days: [] },
        { model: "claude-opus-4-1", input_tokens: 400, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, estimated_cost: null, cost_split: null, tiers: [{ tier: "standard", tokens: 400, estimated_cost: null }], unpriced_tokens: 400, days: [] },
      ],
      days: [],
      accounts: [
        account({ account: "claude-work", tokens: 600, input_tokens: 600, unpriced_tokens: 600, models: ["claude-sonnet-4-5"] }),
        account({ account: "claude-personal", tokens: 400, input_tokens: 400, unpriced_tokens: 400, models: ["claude-opus-4-1"] }),
      ],
    }),
  ]));
  server.setRequests(page([requestRow({ request_id: "m-1", account: "claude-work", model: "claude-sonnet-4-5", input_tokens: 600, prompt_tokens: 600, total_tokens: 600, estimated_cost: null, pricing_source: "unpriced", cache_read_tokens: 0, output_tokens: 0, reasoning_tokens: 0 })]));
  render(<UsagePage />);
  const region = await screen.findByRole("region", { name: "Accounts" });
  expect(within(region).getByText("claude-work")).toBeVisible();
  expect(within(region).getByText("claude-personal")).toBeVisible();
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage · Cost" })).toBeVisible();
  expect(screen.queryByRole("region", { name: "Accounts" })).toBeNull();
  await userEvent.click(screen.getByRole("tab", { name: "Tokens" }));
  expect(await screen.findByRole("region", { name: "Accounts" })).toBeVisible();
});