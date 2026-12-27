import { readFileSync } from "node:fs";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import type { UsageReport, UsageRequestPage, UsageRequestRow } from "../../api/types";
import { codexLimits, createFakeUsageServer, report, type FakeUsageServer } from "./support/fakeUsageServer";
import { sessionPage, sessionRow } from "./support/usageTestData";
import { UsagePage } from "./UsagePage";

const today = new Date().toISOString().slice(0, 10);
const at = `${today}T01:00:00Z`;

let server: FakeUsageServer;
beforeEach(() => {
  server = createFakeUsageServer();
});

type Engine = UsageReport["engines"][number];
type Model = Engine["models"][number];

const model = (over: Partial<Model> = {}): Model => ({
  model: "local-model",
  input_tokens: 400,
  output_tokens: 200,
  cache_read_tokens: 600,
  cache_write_tokens: 0,
  estimated_cost: null,
  cost_split: null,
  tiers: [{ tier: "standard", tokens: 1200, estimated_cost: null }],
  unpriced_tokens: 1200,
  days: [],
  ...over,
});

const engine = (over: Partial<Engine> = {}): Engine => ({
  engine: "claude",
  status: "scanned",
  files_scanned: 1,
  files_skipped: 0,
  history_path: null,
  models: [],
  days: [],
  ...over,
});

const day = (tokens: number, estimated: number | null = null, reported: number | null = null) => ({
  date: today,
  tokens,
  estimated_cost: estimated,
  ...(reported === null ? {} : { reported_cost: reported }),
});

const usageReport = (engines: Engine[]): UsageReport => ({
  host_id: "local",
  scanned_at: at,
  engines,
  devices: [{ device_id: "local", device_name: "This Mac", os: "macos", is_self: true, scanned_at: at, total_tokens: 0, total_cost: null, engines: [] }],
});

const requestRow = (over: Partial<UsageRequestRow> = {}): UsageRequestRow => ({
  id: 1, request_key: "claude:claude-work:-:req-1:a0", workspace: null, account: "claude-work", harness: "claude",
  backend: null, endpoint: null, runtime_version: null, session: null, run: null, bot: null, attempt: 0,
  request_id: "req-1", sequence: 0, at, day: today, evidence: "stream_final", activity: "user",
  model: "local-model", tier: "standard", input_tokens: 400, output_tokens: 200, cache_read_tokens: 600,
  cache_write_tokens: 0, prompt_tokens: 1000, reasoning_tokens: 50, reasoning_in_output: true, total_tokens: 1200,
  semantics: "increment", operation: "billable", reported_cost: null, reported_currency: null,
  estimated_cost: null, cost_currency: null, pricing_source: "rate_card", rate_version: "undated",
  parent_key: null, overlap: "none", billable: true,
  ...over,
});

const page = (rows: UsageRequestRow[], over: Partial<UsageRequestPage> = {}): UsageRequestPage => ({
  requests: rows,
  total: rows.length,
  next_before: null,
  coverage: [],
  ...over,
});

const card = (label: string) => {
  const node = screen
    .getAllByText(label)
    .map((element) => element.closest(".usage-reading-card"))
    .find((element): element is HTMLElement => element instanceof HTMLElement);
  if (!node) throw new Error(`no reading card ${label}`);
  return node;
};

it("tokens overview shows measured tokens, cache hit and an unreported cache write as Unavailable", async () => {
  const data = usageReport([
    engine({
      models: [
        model({
          estimated_cost: 0.0022,
          cost_currency: "USD",
          pricing_source: "rate_card",
          rate_version: "undated",
          reasoning_tokens: 50,
          unpriced_tokens: 0,
          costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 0.0022, reported_cost: null }],
          days: [day(1200, 0.0022)],
        }),
      ],
      days: [day(1200, 0.0022)],
      estimated_cost: 0.0022,
      cost_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 0.0022, reported_cost: null }],
      coverage: ["Local history is aggregated per day and model; request-level attribution is unavailable for calls not recorded through Orbyn."],
    }),
  ]);
  server.setUsage(data);
  server.setRequests(page([requestRow({ cache_write_tokens: null })]));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });

  expect(screen.getByRole("heading", { name: "Measured tokens" })).toBeVisible();
  await waitFor(() => expect(card("Total tokens")).toHaveTextContent("1,200"));
  await waitFor(() => expect(card("Total tokens")).toHaveTextContent("1 request"));
  expect(card("Input")).toHaveTextContent("1,000");
  expect(card("Input")).toHaveTextContent("Uncached 400 · cache read 600");
  expect(card("Output")).toHaveTextContent("200");
  expect(card("Output")).toHaveTextContent("Includes 50 reasoning");
  expect(card("Cache hit")).toHaveTextContent("60%");

  await userEvent.click(screen.getByText("Token breakdown"));
  const cacheWrite = screen.getByRole("row", { name: /Cache write/ });
  expect(cacheWrite).toHaveTextContent("Unavailable");
  expect(cacheWrite).toHaveTextContent("not reported by this provider, not zero");
  expect(screen.getByRole("row", { name: /Cache read/ })).toHaveTextContent("600");
  expect(screen.getByRole("row", { name: /Reasoning/ })).toHaveTextContent("50");

  await userEvent.click(screen.getByText("Coverage & notes"));
  expect(screen.getByText("Unknown is not zero")).toBeVisible();
  expect(screen.getByText("Coverage notes")).toBeVisible();
  expect(screen.getByText(/Local history is aggregated per day and model/)).toBeVisible();

  // The coverage panel explains the labels and lists the live notes.
  await userEvent.click(screen.getByRole("button", { name: "Coverage & partial history" }));
  expect(screen.getByText("Unknown, Unavailable and zero")).toBeVisible();
  expect(screen.getByRole("columnheader", { name: "Case" })).toBeVisible();
  expect(screen.getByText("Partial history is labelled, not hidden")).toBeVisible();

  // Switching tabs opens the Cost reading and keeps the tabs in step.
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
});

it("cost reading separates estimated, reported and unpriced requests and shows provenance", async () => {
  const data = usageReport([
    engine({
      models: [
        model({
          estimated_cost: 0.0022,
          reported_cost: 0.002,
          cost_currency: "USD",
          reported_currency: "USD",
          pricing_source: "mixed",
          unpriced_tokens: 100,
          costs_by_currency: [{ currency: "USD", tokens: 2500, estimated_cost: 0.0022, reported_cost: 0.002 }],
          days: [day(2500, 0.0022, 0.002)],
        }),
      ],
      days: [day(2500, 0.0022, 0.002)],
      estimated_cost: 0.0022,
      reported_cost: 0.002,
      cost_currency: "USD",
      reported_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 2500, estimated_cost: 0.0022, reported_cost: 0.002 }],
    }),
  ]);
  server.setUsage(data);
  server.setRequests(page([
    requestRow({ id: 3, request_id: "req-card", pricing_source: "rate_card", rate_version: "undated", estimated_cost: 0.0022, cost_currency: "USD" }),
    requestRow({ id: 2, request_id: "req-reported", pricing_source: "reported", estimated_cost: null, reported_cost: 0.002, reported_currency: "USD" }),
    requestRow({ id: 1, request_id: "req-unpriced", pricing_source: "unpriced", reported_cost: null, input_tokens: 50, output_tokens: 50, cache_read_tokens: 0, prompt_tokens: 100, total_tokens: 100, model: "atlas-custom-1" }),
  ]));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();

  expect(card("Estimated")).toHaveTextContent("$0.0022");
  expect(card("Reported")).toHaveTextContent("$0.0020");
  expect(card("Unpriced")).toHaveTextContent("100 tokens");
  expect(card("Unpriced")).toHaveTextContent("No rate or reported charge");
  expect(screen.queryByText("Other currencies")).toBeNull();

  await userEvent.click(screen.getByText("Request breakdown"));
  const reported = screen.getByRole("row", { name: /req-reported/ });
  expect(reported).toHaveTextContent("$0.0020");
  expect(reported).toHaveTextContent("Reported");
  expect(reported).toHaveTextContent("provider charge");
  const unpriced = screen.getByRole("row", { name: /req-unpriced/ });
  expect(unpriced).toHaveTextContent("Unpriced");
  expect(unpriced).toHaveTextContent("Unavailable");
  expect(unpriced).toHaveTextContent("no rate or reported charge");

  await userEvent.click(screen.getByText("Rate provenance & notes"));
  expect(screen.getByText("Rate provenance")).toBeVisible();
  expect(screen.getByText("Unpriced is not zero")).toBeVisible();
  expect(screen.getByText("A reported charge replaces an estimate, never adds to it")).toBeVisible();
});

it("unknown splits stay Unknown rather than zero and unpriced is not free", async () => {
  const data = usageReport([
    engine({
      engine: "deepseek",
      models: [
        model({
          model: "deepseek-chat",
          input_tokens: 0,
          output_tokens: 200,
          cache_read_tokens: 0,
          cache_write_tokens: 0,
          unknown_tokens: 1000,
          unpriced_tokens: 1200,
          days: [day(1200)],
        }),
      ],
      days: [day(1200)],
      unpriced_tokens: 1200,
      unknown_tokens: 1000,
    }),
  ]);
  server.setUsage(data);
  server.setRequests(page([
    requestRow({
      harness: "deepseek",
      account: "deepseek-api",
      model: "deepseek-chat",
      request_id: "req-unknown",
      input_tokens: null,
      cache_read_tokens: null,
      cache_write_tokens: null,
      prompt_tokens: 1000,
      reasoning_tokens: null,
      total_tokens: 1200,
      pricing_source: "unpriced",
      estimated_cost: null,
    }),
  ]));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /deepseek-chat/ });

  await waitFor(() => expect(card("Input")).toHaveTextContent("1,000"));
  await waitFor(() => expect(card("Input")).toHaveTextContent("Uncached Unavailable · cache read Unavailable"));
  expect(card("Cache hit")).toHaveTextContent("Unknown");
  await userEvent.click(screen.getByText("Token breakdown"));
  expect(screen.getByRole("row", { name: /Uncached input/ })).toHaveTextContent("Unknown");
  expect(screen.getByRole("row", { name: /Cache read/ })).toHaveTextContent("Unavailable");
  expect(screen.getByRole("row", { name: /^Total/ })).toHaveTextContent("1,200");
  expect(screen.getByText(/1,000 tokens have an unknown split/)).toBeVisible();

  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(card("Unpriced")).toHaveTextContent("1,200 tokens");
  await userEvent.click(screen.getByText("Request breakdown"));
  const unknown = screen.getByRole("row", { name: /req-unknown/ });
  expect(unknown).toHaveTextContent("Unpriced");
  expect(unknown).toHaveTextContent("1,000 input (cache split unknown)");
});

it("cost reading pages older requests and shows a currency that is not combined", async () => {
  const data = usageReport([
    engine({
      models: [
        model({
          estimated_cost: 2,
          cost_currency: "EUR",
          pricing_source: "rate_card",
          costs_by_currency: [{ currency: "EUR", tokens: 1200, estimated_cost: 2, reported_cost: null }],
          days: [day(1200, 2)],
        }),
        model({
          model: "euro-model",
          estimated_cost: null,
          pricing_source: "rate_card",
          unpriced_tokens: 0,
          costs_by_currency: [{ currency: "EUR", tokens: 100, estimated_cost: 1, reported_cost: null }],
          days: [day(100, 1)],
        }),
      ],
      days: [day(1300, 3)],
      costs_by_currency: [{ currency: "EUR", tokens: 1300, estimated_cost: 3, reported_cost: null }],
    }),
  ]);
  server.setUsage(data);
  server.onRequests((req) => {
    if (req.before === undefined) {
      return page([requestRow({ id: 2, request_id: "req-new", estimated_cost: 2, cost_currency: "EUR" })], { total: 2, next_before: 1 });
    }
    return page([requestRow({ id: 1, request_id: "req-old", estimated_cost: 1, cost_currency: "EUR" })], { total: 2, next_before: null });
  });
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(card("Estimated")).toHaveTextContent("€3.00");
  await userEvent.click(screen.getByText("Request breakdown"));
  expect(screen.getByText("Showing newest 1 of 2 requests.")).toBeVisible();
  expect(card("Estimated")).not.toHaveTextContent("1 request");
  expect(card("Unpriced")).toHaveTextContent("1,200 tokens");
  await userEvent.click(screen.getByRole("button", { name: "Show older" }));
  expect(await screen.findByRole("row", { name: /req-old/ })).toBeVisible();
  expect(card("Estimated")).toHaveTextContent("€3.00");
  expect(card("Unpriced")).toHaveTextContent("1,200 tokens");
  expect(screen.getByRole("row", { name: /req-new/ })).toBeVisible();
});

it("account billing keeps a provider statement separate or says not connected", async () => {
  server.setUsage(usageReport([
    engine({
      models: [model({ estimated_cost: 0.002, cost_currency: "USD", pricing_source: "rate_card", unpriced_tokens: 0, costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 0.002, reported_cost: null }], days: [day(1200, 0.002)] })],
      days: [day(1200, 0.002)],
      estimated_cost: 0.002,
      cost_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 0.002, reported_cost: null }],
    }),
    engine({
      engine: "cursor",
      models: [],
      days: [day(140, null)],
      billed_cents: 500,
    }),
  ]));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Account billing" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  const billingTable = screen.getByRole("table", { name: "Billing sources" });
  expect(within(billingTable).getByRole("row", { name: /Grok Build \(Cursor\) account statement/ })).toHaveTextContent("$5.00");
  expect(within(billingTable).getByRole("row", { name: /Local measured requests/ })).toHaveTextContent("$0.0020");
  expect(screen.getByText(/Provider and organization statements are shown separately and never added to local estimates\./)).toBeVisible();
  await userEvent.click(screen.getByText("About account billing"));
  expect(screen.getByText("What is authorized")).toBeVisible();
  // Organization rows do not exist while reporting is not connected: the old present-tense
  // claim is gone and the sentence is conditional on a connection that is not here.
  expect(screen.queryByText("Unmatched external use and delayed data stay in their own rows.")).toBeNull();
  expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
});

it("account billing says not connected when no provider statement exists", async () => {
  server.setUsage(report(101));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Account billing" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  const billingTable = screen.getByRole("table", { name: "Billing sources" });
  expect(within(billingTable).getByRole("row", { name: /Account statement/ })).toHaveTextContent("Not connected");
  expect(await within(billingTable).findByRole("row", { name: /Organization reporting.*Not connected/ })).toBeVisible();
  expect(screen.queryByText(/Account billing is the provider’s own reported charges/)).toBeNull();
  // No organization rows exist, so no present-tense claim that unmatched/delayed rows are shown.
  await userEvent.click(screen.getByText("About account billing"));
  expect(screen.queryByText("Unmatched external use and delayed data stay in their own rows.")).toBeNull();
  expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
});

it("limits stays quota only and the four readings change the page title", async () => {
  server.setUsage(report(101));
  server.setLimits(codexLimits(85));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Limits" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(await screen.findByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuetext", "85% used");
  expect(screen.queryByRole("heading", { name: "Measured tokens" })).toBeNull();
  await userEvent.click(screen.getByRole("tab", { name: "Account billing" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(screen.queryByRole("meter")).toBeNull();
});

it("narrow usage keeps the four tabs in one scrollable row and stacks reading tiles two across", () => {
  const css = readFileSync("src/features/usage/usage.css", "utf8");
  expect(css).toMatch(/\.usage-reading-grid \{\s*grid-template-columns: repeat\(2, minmax\(0, 1fr\)\)/);
  expect(css).toMatch(/\.usage-tabs \{\s*flex-wrap: nowrap;\s*overflow-x: auto;/);
  // Reading styles use theme tokens, so Light, Dark and Dim follow the app's tokens.
  expect(css).toMatch(/\.usage-reading-card \{[^}]*background: var\(--color-sidebar\)/);
});

it("session usage separates context occupancy from cumulative usage and never adds unknown or zero rows", async () => {
  server.setUsage(usageReport([engine({ models: [model()], days: [day(1200)] })]));
  server.setRequests(page([]));
  const chief = sessionRow();
  const worker = sessionRow({
    thread_id: "t-worker",
    title: "Worker attempt 2",
    bot: "U2 · Builder",
    turns: 1,
    steps: 97,
    cumulative_tokens: 5_800_000,
    cache_hit: 0.8,
    speed_tokens_per_second: 74,
    context_used_tokens: 65_536,
    context_window_tokens: 128_000,
    context_percent: 51,
  });
  const silent = sessionRow({
    thread_id: "t-silent",
    title: "Worker attempt 1",
    bot: "U4 · Researcher",
    turns: null,
    steps: null,
    cumulative_tokens: null,
    cache_hit: null,
    speed_tokens_per_second: null,
    context_used_tokens: null,
    context_window_tokens: null,
    context_percent: null,
    unknown: true,
  });
  server.setSessions(
    sessionPage([chief, worker, silent], [
      "Cumulative usage is per session: a parent total may include a worker's usage.",
      "Speed is measured from the first and last cumulative snapshot of a run; single-frame calls show Unknown rather than a guessed rate.",
    ]),
  );
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Sessions" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();

  const chiefRow = await screen.findByRole("row", { name: /Chief of Staff/ });
  expect(within(chiefRow).getByText("Chief thread")).toBeVisible();
  expect(chiefRow).toHaveTextContent("6 · 141");
  expect(chiefRow).toHaveTextContent("8,049,685");
  expect(chiefRow).toHaveTextContent("85.87%");
  expect(chiefRow).toHaveTextContent("~65 tok/s");
  expect(chiefRow).toHaveTextContent("34%");
  expect(card("Context occupancy · current")).toHaveTextContent("34%");
  expect(card("Context occupancy · current")).toHaveTextContent("43,520 / 128,000 tokens");
  expect(card("Cumulative usage · session")).toHaveTextContent("8,049,685");
  expect(card("Cumulative usage · session")).toHaveTextContent("All model calls in this session");
  expect(screen.queryByText(/The same session has two readings/)).toBeNull();
  await userEvent.click(screen.getByText("Notes & definitions"));
  expect(screen.getByText("Do not add these rows")).toBeVisible();
  // Tokens/sec is honest about its basis: the first/last cumulative snapshot window, not provider decode telemetry.
  expect(
    screen.getByText("Speed: timed output tokens ÷ the time between a run's first and last cumulative snapshot (not provider-reported decode time); single-frame calls show —."),
  ).toBeVisible();
  expect(screen.queryByText(/matching decode seconds/)).toBeNull();
  expect(screen.getByText("Definitions")).toBeVisible();
  expect(screen.getByText(/Cumulative usage is per session/)).toBeVisible();
  expect(server.sessionCalls.at(-1)).toMatchObject({ days: 30, thread: undefined });

  // Selecting a worker moves both cards to that session, keeping context and cumulative apart.
  await userEvent.click(screen.getByRole("button", { name: "U2 · Builder" }));
  expect(card("Context occupancy · current")).toHaveTextContent("51%");
  expect(card("Context occupancy · current")).toHaveTextContent("65,536 / 128,000 tokens");
  expect(card("Cumulative usage · session")).toHaveTextContent("5,800,000");

  // Unknown stays Unknown, never zero, and says why.
  await userEvent.click(screen.getByRole("button", { name: "U4 · Researcher" }));
  expect(card("Context occupancy · current")).toHaveTextContent("Unknown");
  expect(card("Cumulative usage · session")).toHaveTextContent("Unknown");
  expect(screen.getByText("Unknown is not zero")).toBeVisible();
  expect(screen.getByText(/has runs but no provider-reported usage/)).toBeVisible();
  const silentRow = screen.getByRole("row", { name: /U4 · Researcher/ });
  expect(silentRow).toHaveTextContent("Unknown");
  expect(silentRow).not.toHaveTextContent("0");
});

it("keeps single-frame session totals when only the speed reading is missing", async () => {
  server.setUsage(usageReport([engine({ models: [model()], days: [day(1200)] })]));
  server.setRequests(page([]));
  server.setSessions(sessionPage([
    sessionRow({ speed_tokens_per_second: 3.5 }),
    sessionRow({
      thread_id: "t-single-frame",
      session: "sess-single-frame",
      title: "Single-frame call",
      bot: "Builder",
      turns: 1,
      steps: 1,
      speed_tokens_per_second: null,
    }),
  ]));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Sessions" }));

  const single = await screen.findByRole("row", { name: /Single-frame call/ });
  const speed = screen.getByRole("columnheader", { name: "Speed" });
  const column = screen.getAllByRole("columnheader").indexOf(speed);
  expect(within(single).getAllByRole("cell")[column]).toHaveTextContent(/^—$/);
  expect(within(single).getByRole("cell", { name: "8,049,685" })).toBeVisible();
  expect(within(single).getByRole("cell", { name: "34%" })).toBeVisible();
  const timed = screen.getByRole("row", { name: /Chief of Staff/ });
  expect(within(timed).getAllByRole("cell")[column]).toHaveTextContent(/^3\.5 tok\/s$/);
});

it("U1 to U3 rendered numbers: measured tokens, cache hit and an unknown split stay exact", async () => {
  // U1/U2 shapes add up to 1,200 measured tokens (400 uncached + 600 cache read + 200 output,
  // 50 reasoning inside output); U3 adds 1,200 tokens whose 1,000 input split is unknown.
  server.setUsage(
    usageReport([
      engine({
        models: [
          model({
            model: "claude-sonnet-4-5",
            input_tokens: 400,
            output_tokens: 200,
            cache_read_tokens: 600,
            cache_write_tokens: 0,
            reasoning_tokens: 50,
            estimated_cost: 0.0022,
            cost_currency: "USD",
            pricing_source: "rate_card",
            rate_version: "undated",
            costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 0.0022, reported_cost: null }],
            days: [day(1200, 0.0022)],
            unknown_tokens: 0,
          }),
          model({
            model: "deepseek-chat",
            input_tokens: 0,
            output_tokens: 200,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost: null,
            pricing_source: "unpriced",
            costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: null, reported_cost: null }],
            days: [day(1200, null)],
            unknown_tokens: 1000,
          }),
        ],
        days: [day(2400)],
        estimated_cost: 0.0022,
        cost_currency: "USD",
        costs_by_currency: [{ currency: "USD", tokens: 2400, estimated_cost: 0.0022, reported_cost: null }],
      }),
    ]),
  );
  server.setRequests(
    page([
      requestRow({
        request_id: "req-u1",
        input_tokens: 400,
        cache_read_tokens: 600,
        cache_write_tokens: null,
        output_tokens: 200,
        reasoning_tokens: 50,
        prompt_tokens: 1000,
        total_tokens: 1200,
        pricing_source: "rate_card",
      }),
      requestRow({
        id: 2,
        request_id: "req-u3",
        harness: "deepseek",
        input_tokens: null,
        cache_read_tokens: null,
        cache_write_tokens: null,
        output_tokens: 200,
        reasoning_tokens: null,
        prompt_tokens: null,
        total_tokens: 1200,
        pricing_source: "unpriced",
        model: "deepseek-chat",
      }),
    ]),
  );
  render(<UsagePage />);
  await screen.findByRole("row", { name: /claude-sonnet-4-5/ });
  // The total can settle from the aggregate usage report before the per-request list arrives; wait for
  // the request-dependent subtitle and unknown-split note together rather than reading them mid-settle.
  await waitFor(() => {
    expect(card("Total tokens")).toHaveTextContent("2 requests");
    expect(card("Total tokens")).toHaveTextContent("1,000 unknown-split");
  });
  expect(card("Input")).toHaveTextContent("1,000");
  expect(card("Input")).toHaveTextContent("Uncached 400 · cache read 600");
  expect(card("Output")).toHaveTextContent("400");
  expect(card("Output")).toHaveTextContent("Includes 50 reasoning");
  expect(card("Cache hit")).toHaveTextContent("60%");
  await userEvent.click(screen.getByText("Token breakdown"));
  expect(
    screen.getAllByRole("row", { name: /Total/ }).some((row) => /2,400/.test(row.textContent ?? "")),
  ).toBe(true);
  expect(screen.getByText(/1,000 tokens have an unknown split/)).toBeVisible();
  // U3's request row keeps its split Unknown, never zero on the Cost reading.
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  await userEvent.click(screen.getByText("Request breakdown"));
  const unknown = await screen.findByRole("row", { name: /req-u3/ });
  expect(unknown).toHaveTextContent("Input Unknown");
  expect(unknown).toHaveTextContent("Unpriced");
});