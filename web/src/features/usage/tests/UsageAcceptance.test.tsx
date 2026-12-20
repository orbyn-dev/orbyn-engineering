import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { UsagePage } from "../UsagePage";
import { createFakeUsageServer, type FakeUsageServer } from "../support/fakeUsageServer";
import { account, day, engine, model, page, requestRow, usageReport } from "../support/usageTestData";

let server: FakeUsageServer;
beforeEach(() => {
  window.localStorage.removeItem("orbyn.usage.v1");
  server = createFakeUsageServer();
});

const card = (label: string) => {
  const node = screen
    .getAllByText(label)
    .map((element) => element.closest(".usage-reading-card"))
    .find((element): element is HTMLElement => element instanceof HTMLElement);
  if (!node) throw new Error(`no reading card ${label}`);
  return node;
};

// ---------------------------------------------------------------- U4
// 140 cumulative snapshot + 20 new attempt = 160 billable; a 70-token context reading is
// recorded for reference only (never billable); the request page has 3 rows and paginates.
const u4Context = requestRow({
  id: 3, request_key: "codex:codex:-:ctx-u4:a0", request_id: "ctx-u4", harness: "codex", account: "codex",
  model: "gpt-5-codex", input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
  prompt_tokens: 0, reasoning_tokens: 0, total_tokens: null, operation: "context", billable: false,
  estimated_cost: null, pricing_source: "unpriced",
});
const u4Attempt = requestRow({
  id: 2, request_key: "codex:codex:-:attempt-2:a0", request_id: "attempt-2", harness: "codex", account: "codex",
  model: "gpt-5-codex", attempt: 1, sequence: 3, input_tokens: 20, output_tokens: 0,
  cache_read_tokens: 0, cache_write_tokens: 0, prompt_tokens: 20, reasoning_tokens: 0,
  total_tokens: 20, operation: "billable", billable: true, overlap: "none", estimated_cost: null, pricing_source: "unpriced",
});
const u4Snapshot = requestRow({
  id: 1, request_key: "codex:codex:-:-:a0", request_id: null, harness: "codex", account: "codex",
  model: "gpt-5-codex", attempt: 0, sequence: 0, input_tokens: 140, output_tokens: 0,
  cache_read_tokens: 0, cache_write_tokens: 0, prompt_tokens: 140, reasoning_tokens: 0,
  total_tokens: 140, semantics: "cumulative", operation: "billable", billable: true, overlap: "none",
  estimated_cost: null, pricing_source: "unpriced",
});
const u4Coverage = "A context-occupancy reading (70 tokens of 200,000) is recorded for reference and never adds billable tokens.";
const u4Report = () => usageReport([
  engine({
    engine: "codex", unpriced_tokens: 160,
    models: [model({
      model: "gpt-5-codex", input_tokens: 160, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
      estimated_cost: null, unpriced_tokens: 160, tiers: [{ tier: "standard", tokens: 160, estimated_cost: null }],
      days: [day(160)],
    })],
    days: [day(160)],
    accounts: [account({ account: "codex", tokens: 160, input_tokens: 160, unpriced_tokens: 160, models: ["gpt-5-codex"] })],
  }),
]);

it("U4: renders cumulative + new attempt as 160 and keeps the 70-token context reading out of spend", async () => {
  server.setUsage(u4Report());
  server.setRequests(page([u4Context, u4Attempt, u4Snapshot], { total: 3, coverage: [u4Coverage] }));
  render(<UsagePage />);
  await screen.findByRole("heading", { name: "Measured tokens" });
  await waitFor(() => {
    expect(card("Total tokens")).toHaveTextContent("160");
    expect(card("Total tokens")).toHaveTextContent("2 requests");
  });
  expect(card("Input")).toHaveTextContent("160");
  expect(card("Cache hit")).toHaveTextContent("0%");
  await userEvent.click(screen.getByText("Coverage & notes"));
  const note = await screen.findByRole("note");
  expect(within(note).getByText(/context-occupancy/)).toBeVisible();
  expect(within(note).getByText(/never adds billable tokens/)).toBeVisible();

  // The context row is stored (requests total 3) but is not billable and is not counted.
  await userEvent.click(screen.getByRole("button", { name: "Coverage & partial history" }));
  expect(screen.getByText(/Request rows/)).toHaveTextContent("3 total");
  expect(screen.getAllByText(/context-occupancy/).length).toBeGreaterThan(0);

  await userEvent.click(screen.getByText("Accounts"));
  const accounts = screen.getByRole("table", { name: "Accounts for Codex" });
  expect(within(accounts).getByRole("row", { name: /codex/ })).toHaveTextContent("160");

  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage · Cost" })).toBeVisible();
  expect(card("Unpriced")).toHaveTextContent("160 tokens");
  expect(screen.getByText(/2 local requests shown · 2 unpriced/)).toBeVisible();
  await userEvent.click(screen.getByText("Request breakdown"));
  const attempt = screen.getByRole("row", { name: /attempt-2/ });
  expect(attempt).toHaveTextContent("20");
  expect(attempt).toHaveTextContent("gpt-5-codex");
  const snapshot = screen.getByRole("row", { name: /codex:codex:-:-:a0/ });
  expect(snapshot).toHaveTextContent("140");
  expect(screen.queryByRole("row", { name: /ctx-u4/ })).toBeNull();
  expect(screen.queryByText(/Showing newest/)).toBeNull();
});

it("U4: paginates the request rows and keeps context out of the billable table", async () => {
  server.setUsage(u4Report());
  server.onRequests((req) => {
    if (req.before === undefined) {
      return page([u4Context, u4Attempt], { total: 3, next_before: 1, coverage: [u4Coverage] });
    }
    return page([u4Snapshot], { total: 3, next_before: null, coverage: [u4Coverage] });
  });
  render(<UsagePage />);
  await screen.findByRole("heading", { name: "Measured tokens" });
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage · Cost" })).toBeVisible();
  await userEvent.click(screen.getByText("Request breakdown"));
  expect(await screen.findByRole("row", { name: /attempt-2/ })).toBeVisible();
  expect(screen.getByText("Showing newest 2 of 3 requests.")).toBeVisible();
  expect(screen.queryByRole("row", { name: /ctx-u4/ })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Show older" }));
  expect(await screen.findByRole("row", { name: /codex:codex:-:-:a0/ })).toHaveTextContent("140");
  expect(screen.getByRole("row", { name: /attempt-2/ })).toBeVisible();
  expect(screen.queryByText(/Showing newest/)).toBeNull();
  expect(server.requestCalls.some((call) => call.before === 1)).toBe(true);
});

// ---------------------------------------------------------------- U5
// Two accounts 600 + 400 on one driver family, an imported history repeat counted once, and
// each account keeps its own model identity.
const u5Work = requestRow({
  id: 2, request_key: "claude:claude-work:-:m-2:a0", request_id: "m-2", harness: "claude",
  account: "claude-work", model: "claude-sonnet-4-5", input_tokens: 600, output_tokens: 0,
  cache_read_tokens: 0, cache_write_tokens: 0, prompt_tokens: 600, reasoning_tokens: 0,
  total_tokens: 600, operation: "billable", billable: true, overlap: "none", estimated_cost: null, pricing_source: "unpriced",
});
const u5Personal = requestRow({
  id: 1, request_key: "claude:claude-personal:-:m-1:a0", request_id: "m-1", harness: "claude",
  account: "claude-personal", model: "claude-opus-4-1", input_tokens: 400, output_tokens: 0,
  cache_read_tokens: 0, cache_write_tokens: 0, prompt_tokens: 400, reasoning_tokens: 0,
  total_tokens: 400, operation: "billable", billable: true, overlap: "none", estimated_cost: null, pricing_source: "unpriced",
});
const u5Report = () => usageReport([
  engine({
    engine: "claude", unpriced_tokens: 1000,
    models: [
      model({ model: "claude-sonnet-4-5", input_tokens: 600, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, unpriced_tokens: 600, tiers: [{ tier: "standard", tokens: 600, estimated_cost: null }] }),
      model({ model: "claude-opus-4-1", input_tokens: 400, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, unpriced_tokens: 400, tiers: [{ tier: "standard", tokens: 400, estimated_cost: null }] }),
    ],
    days: [],
    accounts: [
      account({ account: "claude-work", tokens: 600, input_tokens: 600, unpriced_tokens: 600, models: ["claude-sonnet-4-5"] }),
      account({ account: "claude-personal", tokens: 400, input_tokens: 400, unpriced_tokens: 400, models: ["claude-opus-4-1"] }),
    ],
  }),
]);

it("U5: renders 600 + 400 accounts, models and the deduped import once", async () => {
  server.setUsage(u5Report());
  server.setRequests(page([u5Work, u5Personal], { total: 2 }));
  render(<UsagePage />);
  await screen.findByRole("heading", { name: "Measured tokens" });
  await waitFor(() => {
    expect(card("Total tokens")).toHaveTextContent("1,000");
    expect(card("Total tokens")).toHaveTextContent("2 requests");
  });
  expect(card("Total tokens")).not.toHaveTextContent("1,600");
  expect(card("Total tokens")).not.toHaveTextContent("1,400");

  await userEvent.click(screen.getByText("Accounts"));
  const accounts = screen.getByRole("table", { name: "Accounts for Claude" });
  const work = accounts.querySelector('tr[data-account="claude-work"]');
  const personal = accounts.querySelector('tr[data-account="claude-personal"]');
  expect(work).toHaveTextContent("600");
  expect(work).toHaveTextContent("Input 600");
  expect(work).toHaveTextContent("Unpriced");
  expect(work).toHaveTextContent("600 tokens with no rate or reported charge");
  expect(work).toHaveTextContent("claude-sonnet-4-5");
  expect(personal).toHaveTextContent("400");
  expect(personal).toHaveTextContent("claude-opus-4-1");
  expect(accounts.querySelectorAll("tbody tr")).toHaveLength(2);
  expect(screen.getByText(/1,000 tokens · 2 accounts · 2 models/)).toBeVisible();

  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage · Cost" })).toBeVisible();
  await userEvent.click(screen.getByText("Request breakdown"));
  expect(screen.getAllByRole("row", { name: /m-1/ })).toHaveLength(1);
  expect(screen.getAllByRole("row", { name: /m-2/ })).toHaveLength(1);
  const workRow = screen.getByRole("row", { name: /m-2/ });
  expect(workRow).toHaveTextContent("claude-work");
  expect(workRow).toHaveTextContent("claude-sonnet-4-5");
  const personalRow = screen.getByRole("row", { name: /m-1/ });
  expect(personalRow).toHaveTextContent("claude-personal");
  expect(personalRow).toHaveTextContent("claude-opus-4-1");
  expect(card("Unpriced")).toHaveTextContent("1,000 tokens");
  expect(screen.getByText(/2 local requests shown · 2 unpriced/)).toBeVisible();
});

// ---------------------------------------------------------------- U6
// Parent 1,000 already includes the worker's 300: Crew total 1,000; the unreconciled 50 stays
// counted and flagged; a worker counted under the parent is shown, not added.
const u6ParentKey = "claude:claude-work:-:parent-u6:a0";
const u6WorkerKey = "claude:claude-work:-:worker-u6:a0";
const u6Parent = requestRow({
  id: 3, request_key: u6ParentKey, request_id: "parent-u6", harness: "claude", account: "claude-work",
  model: "claude-sonnet-4-5", input_tokens: 1000, output_tokens: 0, cache_read_tokens: 0,
  cache_write_tokens: 0, prompt_tokens: 1000, reasoning_tokens: 0, total_tokens: 1000,
  operation: "billable", billable: true, overlap: "includes_children", parent_key: null,
  estimated_cost: null, pricing_source: "unpriced",
});
const u6Worker = requestRow({
  id: 2, request_key: u6WorkerKey, request_id: "worker-u6", harness: "claude", account: "claude-work",
  model: "claude-sonnet-4-5", input_tokens: 300, output_tokens: 0, cache_read_tokens: 0,
  cache_write_tokens: 0, prompt_tokens: 300, reasoning_tokens: 0, total_tokens: 300,
  operation: "billable", billable: false, overlap: "included_in_parent", parent_key: u6ParentKey,
  estimated_cost: null, pricing_source: "unpriced",
});
const u6Unreconciled = requestRow({
  id: 1, request_key: "claude:claude-work:-:worker-u6b:a0", request_id: "worker-u6b", harness: "claude",
  account: "claude-work", model: "claude-sonnet-4-5", input_tokens: 50, output_tokens: 0,
  cache_read_tokens: 0, cache_write_tokens: 0, prompt_tokens: 50, reasoning_tokens: 0, total_tokens: 50,
  operation: "billable", billable: true, overlap: "unreconciled", parent_key: u6ParentKey,
  estimated_cost: null, pricing_source: "unpriced",
});
const u6Coverage = [
  "One worker request is included in its parent and is shown once, not added again.",
  "A worker request overlaps a parent without explicit reconciliation; both remain counted and the overlap is unreconciled.",
];
const u6Report = () => usageReport([
  engine({
    engine: "claude", unpriced_tokens: 1050, coverage: u6Coverage,
    models: [model({ model: "claude-sonnet-4-5", input_tokens: 1050, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, unpriced_tokens: 1050, tiers: [{ tier: "standard", tokens: 1050, estimated_cost: null }] })],
    days: [],
    accounts: [account({ account: "claude-work", tokens: 1050, input_tokens: 1050, unpriced_tokens: 1050, models: ["claude-sonnet-4-5"] })],
    contributions: [{ request_key: u6WorkerKey, parent_key: u6ParentKey, account: "claude-work", model: "claude-sonnet-4-5", tokens: 300, relation: "included_in_parent" }],
  }),
]);

it("U6: renders 1,050 once with the unreconciled overlap visible and the included worker not added", async () => {
  server.setUsage(u6Report());
  server.setRequests(page([u6Unreconciled, u6Worker, u6Parent], { total: 3, coverage: u6Coverage }));
  render(<UsagePage />);
  await screen.findByRole("heading", { name: "Measured tokens" });
  await waitFor(() => {
    expect(card("Total tokens")).toHaveTextContent("1,050");
    expect(card("Total tokens")).toHaveTextContent("2 requests");
  });
  expect(card("Total tokens")).not.toHaveTextContent("1,350");
  await userEvent.click(screen.getByText("Coverage & notes"));
  const coverage = within(screen.getByRole("note"));
  expect(coverage.getByText(/included in its parent/)).toBeVisible();
  expect(coverage.getByText(/unreconciled/)).toBeVisible();

  // The account row is also 1,050: the included 300 is not added a second time.
  await userEvent.click(screen.getByText("Accounts"));
  const accounts = screen.getByRole("table", { name: "Accounts for Claude" });
  const work = accounts.querySelector('tr[data-account="claude-work"]');
  expect(work).toHaveTextContent("1,050");
  expect(work).not.toHaveTextContent("1,350");
  expect(work).toHaveTextContent("1,050 tokens with no rate or reported charge");

  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage · Cost" })).toBeVisible();
  await userEvent.click(screen.getByText("Request breakdown"));
  expect(await screen.findByRole("row", { name: /parent-u6/ })).toHaveTextContent("1,000");
  expect(screen.getByRole("row", { name: /worker-u6b/ })).toHaveTextContent("50");
  // The worker is counted under the parent: not a billable row and not added to Unpriced.
  expect(screen.queryByRole("row", { name: /:worker-u6:/ })).toBeNull();
  expect(screen.getByText("1 request is counted under another source (a parent request, local history or account billing) and not added here.")).toBeVisible();
  expect(card("Unpriced")).toHaveTextContent("1,050 tokens");
  expect(screen.getByText(/2 local requests shown · 2 unpriced/)).toBeVisible();
});

// Multiple requests counted under another source: one worker included in its parent and one
// already counted by local history. Neither adds to the total, and the Cost note pluralizes.
it("cost note counts multiple requests counted under another source and never adds them", async () => {
  const parentKey = "claude:claude-work:-:parent-included:a0";
  const workerKey = "claude:claude-work:-:worker-included:a0";
  const historyKey = "claude:claude-work:-:history-included:a0";
  const parent = requestRow({
    id: 3, request_key: parentKey, request_id: "parent-included", harness: "claude", account: "claude-work",
    model: "claude-sonnet-4-5", input_tokens: 1000, output_tokens: 0, cache_read_tokens: 0,
    cache_write_tokens: 0, prompt_tokens: 1000, reasoning_tokens: 0, total_tokens: 1000,
    operation: "billable", billable: true, overlap: "includes_children", parent_key: null,
    estimated_cost: null, pricing_source: "unpriced",
  });
  const worker = requestRow({
    id: 2, request_key: workerKey, request_id: "worker-included", harness: "claude", account: "claude-work",
    model: "claude-sonnet-4-5", input_tokens: 300, output_tokens: 0, cache_read_tokens: 0,
    cache_write_tokens: 0, prompt_tokens: 300, reasoning_tokens: 0, total_tokens: 300,
    operation: "billable", billable: false, overlap: "included_in_parent", parent_key: parentKey,
    estimated_cost: null, pricing_source: "unpriced",
  });
  const history = requestRow({
    id: 1, request_key: historyKey, request_id: "history-included", harness: "claude", account: "claude-work",
    model: "claude-sonnet-4-5", input_tokens: 200, output_tokens: 0, cache_read_tokens: 0,
    cache_write_tokens: 0, prompt_tokens: 200, reasoning_tokens: 0, total_tokens: 200,
    evidence: "history_scan", operation: "billable", billable: false, overlap: "included_in_history",
    parent_key: null, estimated_cost: null, pricing_source: "unpriced",
  });
  const notes = [
    "One worker request is included in its parent and is shown once, not added again.",
    "One request is already counted by local history and is shown once, not added again.",
  ];
  server.setUsage(usageReport([
    engine({
      engine: "claude", unpriced_tokens: 1000, coverage: notes,
      models: [model({ model: "claude-sonnet-4-5", input_tokens: 1000, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, unpriced_tokens: 1000, tiers: [{ tier: "standard", tokens: 1000, estimated_cost: null }] })],
      days: [],
      accounts: [account({ account: "claude-work", tokens: 1000, input_tokens: 1000, unpriced_tokens: 1000, models: ["claude-sonnet-4-5"] })],
      contributions: [
        { request_key: workerKey, parent_key: parentKey, account: "claude-work", model: "claude-sonnet-4-5", tokens: 300, relation: "included_in_parent" },
        { request_key: historyKey, parent_key: null, account: "claude-work", model: "claude-sonnet-4-5", tokens: 200, relation: "included_in_history" },
      ],
    }),
  ]));
  server.setRequests(page([history, worker, parent], { total: 3, coverage: notes }));
  render(<UsagePage />);
  await screen.findByRole("heading", { name: "Measured tokens" });
  await waitFor(() => {
    expect(card("Total tokens")).toHaveTextContent("1,000");
    expect(card("Total tokens")).toHaveTextContent("1 request");
  });
  expect(card("Total tokens")).not.toHaveTextContent("1,500");
  await userEvent.click(screen.getByText("Accounts"));
  const accounts = screen.getByRole("table", { name: "Accounts for Claude" });
  expect(accounts.querySelector('tr[data-account="claude-work"]')).toHaveTextContent("1,000");

  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage · Cost" })).toBeVisible();
  await userEvent.click(screen.getByText("Request breakdown"));
  expect(await screen.findByRole("row", { name: /parent-included/ })).toHaveTextContent("1,000");
  expect(screen.queryByRole("row", { name: /worker-included/ })).toBeNull();
  expect(screen.queryByRole("row", { name: /history-included/ })).toBeNull();
  expect(screen.getByText("2 requests are counted under another source (a parent request, local history or account billing) and not added here.")).toBeVisible();
  expect(card("Unpriced")).toHaveTextContent("1,000 tokens");
  expect(screen.getByText(/1 local request shown · 1 unpriced/)).toBeVisible();
});
