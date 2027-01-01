import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { UsageRequestPage, UsageSessionPage } from "../../../api/types";
import { createMockApi } from "../../../../mock/api";
import { useUi } from "../../../product/state/ui";
import { codexLimits, createFakeUsageServer, deferredResponse, jsonResponse, report, type FakeUsageServer } from "../support/fakeUsageServer";
import { day, engine, model, page, requestRow, sessionPage, sessionRow, usageReport } from "../support/usageTestData";
import type { ApiFailure } from "../api";
import { UsageCostDetails } from "../UsageCostDetails";
import { UsagePage } from "../UsagePage";
import { UsageView } from "../UsageView";

function stubMockApiFetch(mock: ReturnType<typeof createMockApi>) {
  vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    const reply = mock.handle(method, url, body);
    return Promise.resolve(jsonResponse(reply.body ?? null, reply.status));
  });
}

const card = (label: string) => {
  const node = screen
    .getAllByText(label)
    .map((element) => element.closest(".usage-reading-card"))
    .find((element): element is HTMLElement => element instanceof HTMLElement);
  if (!node) throw new Error(`no reading card ${label}`);
  return node;
};

/** The priced report the mock serves alongside a wrong-shaped request page. */
const pricedReport = () =>
  usageReport([
    engine({
      models: [
        model({
          estimated_cost: 0.0022,
          cost_currency: "USD",
          pricing_source: "rate_card",
          rate_version: "undated",
          unpriced_tokens: 0,
          costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 0.0022, reported_cost: null }],
          days: [day(1200, 0.0022)],
        }),
      ],
      days: [day(1200, 0.0022)],
      estimated_cost: 0.0022,
      cost_currency: "USD",
      costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 0.0022, reported_cost: null }],
    }),
  ]);

let server: FakeUsageServer;
beforeEach(() => {
  window.localStorage.clear();
  server = createFakeUsageServer();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("renders every Usage reading when the requests route answers with the report shape", async () => {
  const report = pricedReport();
  server.setUsage(report);
  // The QA regression: /api/usage/requests answered with a UsageReport (no requests array).
  server.onRequests(() => report as unknown as UsageRequestPage);
  server.setSessions(sessionPage([sessionRow()]));
  server.setLimits(codexLimits(85));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });

  // Tokens stays up and says the request-level read was malformed instead of crashing.
  expect(screen.getByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(await screen.findByText("Request-level usage could not be read")).toBeVisible();
  expect(card("Total tokens")).toHaveTextContent("1,200");
  expect(screen.queryByText("This screen did not open")).toBeNull();

  // Cost (the reported crash) renders its cards and an honest error, with no request table.
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(await screen.findByText("Request-level usage could not be read")).toBeVisible();
  expect(screen.getByText(/The cost totals and rate provenance below come from the report/)).toBeVisible();
  expect(card("Estimated")).toHaveTextContent("$0.0022");
  expect(card("Estimated")).toHaveTextContent("request detail unavailable");
  expect(card("Reported")).toHaveTextContent("Unavailable");
  expect(screen.queryByRole("table", { name: /Request/ })).toBeNull();
  expect(screen.queryByText("Request-level pricing evidence is not available for this scope")).toBeNull();

  // Limits and Account billing stay their own readings.
  await userEvent.click(screen.getByRole("tab", { name: "Limits" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(await screen.findByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuetext", "85% used");
  await userEvent.click(screen.getByRole("tab", { name: "Account billing" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(screen.getByRole("row", { name: /Account statement/ })).toHaveTextContent("Not connected");

  // Sessions tab is directly reachable and renders its own page shape.
  await userEvent.click(screen.getByRole("tab", { name: "Sessions" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  const chief = await screen.findByRole("row", { name: /Chief of Staff/ });
  expect(chief).toHaveTextContent("8,049,685");
  expect(screen.queryByText("This screen did not open")).toBeNull();
});

it("shows an honest error for a wrong-shaped session page instead of crashing", async () => {
  server.setUsage(pricedReport());
  server.onSessions(() => pricedReport() as unknown as UsageSessionPage);
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Sessions" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(await screen.findByText("Session usage could not be read")).toBeVisible();
  expect(screen.getByText(/Nothing is shown as zero/)).toBeVisible();
  expect(screen.queryByRole("row", { name: /Chief of Staff/ })).toBeNull();
  expect(screen.queryByText("This screen did not open")).toBeNull();
});

it("keeps aggregate cost and token totals when local request detail is empty", () => {
  const report = pricedReport();
  const common = { only: null, nameOf: (id: string) => id };
  const requests = { requests: [], total: 0, next_before: null, coverage: [] };
  const view = render(<UsageCostDetails {...common} report={report} requests={requests} />);
  expect(card("Estimated")).toHaveTextContent("$0.0022");
  expect(card("Estimated")).not.toHaveTextContent(/0 requests/);
  expect(card("Reported")).not.toHaveTextContent(/0 requests/);
  expect(card("Unpriced")).toHaveTextContent("0 tokens");
  const legacy = model({ model: "legacy", unpriced_tokens: undefined });
  const mixed = usageReport([engine({ models: [model(), legacy] })]);
  view.rerender(<UsageCostDetails {...common} report={mixed} requests={requests} />);
  expect(card("Unpriced")).toHaveTextContent("Unavailable");
  const large = model({ model: "large", unpriced_tokens: Number.MAX_SAFE_INTEGER });
  const overflow = usageReport([engine({ models: [model(), large] })]);
  view.rerender(<UsageCostDetails {...common} report={overflow} requests={requests} />);
  expect(card("Unpriced")).toHaveTextContent("Unavailable");
  view.rerender(<UsageCostDetails {...common} report={usageReport([engine({ models: [model()] })])} requests={requests} />);
  expect(card("Unpriced")).toHaveTextContent("1,200 tokens");
});

it("UsageCostDetails separates an absent page from a malformed one", async () => {
  const report = pricedReport();
  const common = { report, only: null, nameOf: (id: string) => id };
  const malformed = render(<UsageCostDetails {...common} requests={report as unknown as UsageRequestPage} />);
  expect(screen.getByText("Request-level usage could not be read")).toBeVisible();
  expect(card("Estimated")).toHaveTextContent("$0.0022");
  expect(card("Estimated")).toHaveTextContent("request detail unavailable");
  expect(screen.queryByText(/Request-level pricing evidence is not available for this scope/)).toBeNull();
  malformed.unmount();

  render(<UsageCostDetails {...common} requests={null} />);
  expect(screen.queryByText("Request-level usage could not be read")).toBeNull();
  await userEvent.click(screen.getByText("Request breakdown"));
  expect(screen.getByText(/Request-level pricing evidence is not available for this scope/)).toBeVisible();
  expect(card("Estimated")).toHaveTextContent("$0.0022");
  expect(card("Estimated")).toHaveTextContent("request detail unavailable");
});

it("renders two accounts sharing one model without duplicate React keys", async () => {
  const duplicate = usageReport([
    engine({
      engine: "codex",
      models: [
        model({ model: "gpt-5.2-codex", days: [day(1200)] }),
        model({ model: "gpt-5.2-codex", days: [day(1200)] }),
      ],
      days: [day(2400)],
    }),
  ]);
  const errors = vi.spyOn(console, "error").mockImplementation(() => {});
  const { rerender } = render(
    <UsageView report={duplicate} metric="tokens" days={30} only={null} now={Date.now()} nameOf={(id) => id} onSaved={() => undefined} />,
  );
  // Both account rows stay visible: the key includes the row position, not only engine:model.
  expect(await screen.findAllByRole("button", { name: "Set price for gpt-5.2-codex" })).toHaveLength(2);
  await waitFor(() => expect(errors.mock.calls.some((call) => call.some((arg) => String(arg).includes("same key")))).toBe(false));

  rerender(
    <UsageView report={duplicate} metric="cost" days={30} only={null} now={Date.now()} nameOf={(id) => id} onSaved={() => undefined} />,
  );
  expect(await screen.findAllByRole("button", { name: "Set price for gpt-5.2-codex" })).toHaveLength(2);
  expect(errors.mock.calls.some((call) => call.some((arg) => String(arg).includes("same key")))).toBe(false);
});

it("renders every Usage reading against the development mock API without crashing", async () => {
  const mock = createMockApi();
  // The mock's Limits route answers only in a limits scenario; the Usage report is the same fixture.
  mock.reset("limits-near");
  stubMockApiFetch(mock);
  const errors = vi.spyOn(console, "error").mockImplementation(() => {});
  render(<UsagePage />);

  // Tokens: the mock's merged report has two Codex accounts on gpt-5.2-codex (R3), and both render.
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(await screen.findAllByRole("button", { name: "Set price for gpt-5.2-codex" })).toHaveLength(2);
  expect(screen.queryByText("This screen did not open")).toBeNull();

  // Cost: the reported crash (R2). Request rows come from the mock's /api/usage/requests page.
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  await userEvent.click(screen.getByText("Request breakdown"));
  expect((await screen.findAllByText(/mock-codex-/)).length).toBeGreaterThan(0);
  expect(screen.queryByText("This screen did not open")).toBeNull();
  expect(screen.queryByText("Request-level usage could not be read")).toBeNull();

  // Limits and Account billing remain their own readings.
  await userEvent.click(screen.getByRole("tab", { name: "Limits" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  // The mock's limits fixture uses its fixed clock, so windows can read as ended; the Limits
  // reading itself renders its rows and never falls through to the request page.
  expect((await screen.findAllByText("5-hour window")).length).toBeGreaterThan(0);
  expect(screen.queryByText("Request-level usage could not be read")).toBeNull();
  await userEvent.click(screen.getByRole("tab", { name: "Account billing" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(screen.getByRole("row", { name: /Account statement/ })).toHaveTextContent("Not connected");

  // Sessions tab comes from the mock's /api/usage/sessions page (zero and Unknown stay apart).
  await userEvent.click(screen.getByRole("tab", { name: "Sessions" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(await screen.findByRole("row", { name: /Chief of Staff/ })).toHaveTextContent("Chief thread");
  expect(await screen.findByRole("row", { name: /U3 · Reviewer/ })).toHaveTextContent("0 · 0");
  expect(await screen.findByRole("row", { name: /U4 · Researcher/ })).toHaveTextContent("Unknown");

  // No duplicate React key errors across the readings (R3).
  expect(errors.mock.calls.some((call) => call.some((arg) => String(arg).includes("same key")))).toBe(false);
});

it("computes the monthly spend budget bar from canonical model/daily totals instead of $0.00", async () => {
  useUi.getState().setPrefs({
    spendCaps: { dailyCapUsd: null, monthlyCapUsd: 50, alertAtPercent: 80, pauseCrewAtLimit: false },
  });
  const mock = createMockApi();
  stubMockApiFetch(mock);

  render(<UsagePage />);
  await userEvent.click(await screen.findByRole("tab", { name: "Cost" }));
  const callout = await screen.findByText(/Monthly budget/);
  const spendBox = callout.closest("[data-usage-spend-caps='true']") as HTMLElement;
  expect(spendBox).toHaveTextContent("Monthly budget · $16.65 / $50.00");
  expect(spendBox).not.toHaveTextContent("$0.00 / $50.00");
  const meter = spendBox.querySelector("[role='progressbar']");
  expect(meter).toHaveAttribute("aria-valuenow", "33");
  expect(spendBox.innerHTML).not.toMatch(/--bg-subtle|--status-error|--status-warn|--accent\b|#ef4444|#f59e0b|#2563eb/);
});

it("keeps Usage tabs unclipped, Limits left-aligned, Sessions scrollable with 24px+ row buttons, and page-actions centered", () => {
  const usageCss = readFileSync(join(process.cwd(), "src/features/usage/usage.css"), "utf8");
  const chromeCss = readFileSync(join(process.cwd(), "src/app/shell/styles/shell-chrome.css"), "utf8");

  expect(usageCss).toMatch(/\.usage-tabs button\s*\{[^}]*flex:\s*none;[^}]*white-space:\s*nowrap;/s);
  const limitsBlock = /\.usage-body\.limits\s*\{([^}]*)\}/.exec(usageCss)?.[1] ?? "";
  expect(limitsBlock).not.toContain("margin-inline: auto");
  expect(usageCss).toMatch(/\.usage-session-table\s*\{[^}]*min-width:\s*640px;[^}]*overflow-wrap:\s*normal;/s);
  expect(usageCss).toMatch(/\.usage-session-agent\s*\{[^}]*min-height:\s*var\(--hit\);/s);
  expect(chromeCss).toMatch(/\.page-actions\s*\{[^}]*align-items:\s*center;/s);
});

for (const scope of [null, "claude", "codex"] as const) {
  for (const reverse of [false, true]) {
    it(`keeps rate provenance for scope=${scope ?? "all"} reverse=${reverse}`, async () => {
      const names: Record<string, string> = { claude: "Claude Code", codex: "Codex" };
      const rows = ["claude", "codex"].map((name, i) =>
        engine({
          engine: name,
          models: [
            model({
              model: "same-model",
              pricing_source: "rate_card",
              rate_version: "shared-2026-01",
              estimated_cost: i + 1,
              cost_currency: "USD",
              reported_cost: undefined,
            }),
          ],
        }),
      );
      render(
        <UsageCostDetails
          report={usageReport(reverse ? [...rows].reverse() : rows)}
          requests={page([])}
          only={scope}
          nameOf={(id) => names[id] ?? id}
        />,
      );
      await userEvent.click(screen.getByText("Rate provenance & notes"));
      const items = Array.from(document.querySelectorAll(".usage-rate-card .usage-key-list li"));
      expect(items).toHaveLength(scope === null ? 2 : 1);
      for (const [index, name] of ["claude", "codex"].entries()) {
        const label = names[name]!;
        const item = items.find((entry) => entry.textContent?.includes(label));
        if (scope === null || name === scope) {
          expect(item).toBeDefined();
          expect(item).toBeVisible();
          expect(item).toHaveTextContent("same-model");
          expect(item).toHaveTextContent(label);
          expect(item).toHaveTextContent(`estimated $${index + 1}.00`);
          expect(item).toHaveTextContent("shared-2026-01");
        } else {
          expect(item).toBeUndefined();
        }
      }
    });
  }
}

it("sums estimated and reported costs when the same engine repeats a provenance key", async () => {
  const duplicate = usageReport([
    engine({
      engine: "claude",
      models: [
        model({
          model: "shared-model",
          pricing_source: "rate_card",
          rate_version: "v2026-02",
          estimated_cost: 1.25,
          cost_currency: "USD",
          reported_cost: 0.5,
          reported_currency: "USD",
        }),
        model({
          model: "shared-model",
          pricing_source: "rate_card",
          rate_version: "v2026-02",
          estimated_cost: 2.75,
          cost_currency: "USD",
          reported_cost: 1.5,
          reported_currency: "USD",
        }),
      ],
    }),
  ]);
  render(
    <UsageCostDetails
      report={duplicate}
      requests={page([])}
      only={null}
      nameOf={(id) => (id === "claude" ? "Claude Code" : id)}
    />,
  );
  await userEvent.click(screen.getByText("Rate provenance & notes"));
  const items = Array.from(document.querySelectorAll(".usage-rate-card .usage-key-list li"));
  expect(items).toHaveLength(1);
  expect(items[0]).toHaveTextContent("shared-model");
  expect(items[0]).toHaveTextContent("Claude Code");
  expect(items[0]).toHaveTextContent("estimated $4.00");
  expect(items[0]).toHaveTextContent("reported $2.00");
  expect(items[0]).toHaveTextContent("v2026-02");
});

it("distinguishes initial load errors from page-1 refresh errors on UsageCostDetails", async () => {
  const reportData = pricedReport();
  const view = render(
    <UsageCostDetails
      report={reportData}
      requests={null}
      requestsError={{ code: "unavailable", message: "Requests offline", status: 503 } as ApiFailure}
      requestsErrorSource="load"
      only={null}
      nameOf={(id) => id}
    />,
  );
  await userEvent.click(screen.getByText("Request breakdown"));
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t load request-level usage");
  expect(screen.getByRole("alert")).toHaveTextContent("Requests offline");

  view.rerender(
    <UsageCostDetails
      report={reportData}
      requests={page(
        [requestRow({ id: 2, request_id: "req-new", request_key: "claude:claude-work:-:req-new:a0" })],
        { total: 2, next_before: 1 },
      )}
      requestsError={{ code: "unavailable", message: "Refresh failed", status: 503 } as ApiFailure}
      requestsErrorSource="load"
      only={null}
      nameOf={(id) => id}
      loadMore={() => undefined}
    />,
  );
  const alert = screen.getByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t refresh request-level usage");
  expect(alert).toHaveTextContent("Refresh failed");
  expect(screen.queryByText("Couldn’t load older requests")).toBeNull();
  expect(screen.getByRole("button", { name: "Show older" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
});

it("communicates a failed older read and keeps the existing row available for retry", async () => {
  const errors = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    const held = deferredResponse<UsageRequestPage>();
    let reads = 0;
    server.setUsage(report(1200));
    server.onRequests((req) => {
      if (req.before === undefined) {
        return page(
          [requestRow({ id: 2, request_id: "req-new", request_key: "claude:claude-work:-:req-new:a0" })],
          { total: 2, next_before: 1 },
        );
      }
      if (++reads === 1) return held.promise;
      return page(
        [requestRow({ id: 1, request_id: "req-old", request_key: "claude:claude-work:-:req-old:a0" })],
        { total: 2 },
      );
    });
    render(<UsagePage />);
    await screen.findByRole("row", { name: /local-model/ });
    await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
    await userEvent.click(await screen.findByText("Request breakdown"));
    const older = await screen.findByRole("button", { name: "Show older" });
    await userEvent.click(older);
    await waitFor(() => expect(reads).toBe(1));
    const pending = older.matches(":disabled,[aria-busy=true],[aria-disabled=true]") || /loading older/i.test(document.body.textContent ?? "");
    await act(async () => {
      held.fail("unavailable", "Older requests unavailable", 503);
      await held.promise;
    });
    expect(pending).toBe(true);
    expect(screen.getByRole("alert")).toHaveTextContent(/Couldn’t load older requests/);
    expect(screen.getByRole("alert")).toHaveTextContent(/Older requests unavailable/);
    expect(screen.getByRole("row", { name: /req-new/ })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("row", { name: /req-old/ })).toBeVisible();
    expect(screen.getByRole("row", { name: /req-new/ })).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(reads).toBe(2);
    expect(errors.mock.calls.some((call) => call.some((arg) => String(arg).includes("same key")))).toBe(false);
  } finally {
    errors.mockRestore();
  }
});
