import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { OutcomeDigestCard } from "./OutcomeDigestCard";
import type { OutcomeDigestReport } from "./outcomeDigestApi";

function sampleReport(over: Partial<OutcomeDigestReport> = {}): OutcomeDigestReport {
  return {
    project_id: "proj-1",
    window_start_ms: 1_700_000_000_000,
    window_end_ms: 1_700_604_800_000, // 7 days
    total_candidates: 8,
    verified_count: 4,
    failed_count: 2,
    unknown_count: 1,
    cancelled_count: 1,
    reversals_count: 2,
    verified_reversals_count: 1,
    median_lead_time_ms: 1_800_000, // 30m
    p95_lead_time_ms: 5_400_000, // 1h 30m
    total_intervention_count: 5,
    total_intervention_ms: 900_000, // 15m
    intervention_rate_bps: 3_750, // 37.5%
    intervention_reasons: {
      approved_once: 3,
      question_answered: 2,
    },
    known_cost_micros: null,
    cost_micros_by_unit: {
      claude: 1_250_000,
      codex: 750_000,
    },
    known_cost_candidates: 6,
    unknown_cost_candidates: 2,
    partial_cost_data: true,
    cost_per_verified_micros: null,
    known_tokens_total: 2_400_000,
    known_token_candidates: 6,
    unknown_token_candidates: 2,
    tokens_per_verified: null,
    partial_data_reasons: [
      "unknown_outcomes: 1 of 8 candidate(s) ended without verified or failed outcome",
      "missing_cost: 2 of 8 candidate(s) missing cost_micros",
      "mixed_billing_units: cost_micros spans 2 engine units (claude, codex); single total omitted",
    ],
    evidence_links: [],
    ...over,
  };
}

describe("OutcomeDigestCard", () => {
  it("separates verified, failed, unknown, and cancelled outcomes and shows reversals", () => {
    render(<OutcomeDigestCard projectId="proj-1" report={sampleReport()} />);

    const outcomes = screen.getByTestId("outcome-digest-outcomes");
    expect(outcomes).toHaveTextContent("Verified4");
    expect(outcomes).toHaveTextContent("Failed2");
    expect(outcomes).toHaveTextContent("Unknown (unverified)1");
    expect(outcomes).toHaveTextContent("Cancelled1");
    expect(outcomes).toHaveTextContent("never counted as Verified");

    const reversals = screen.getByTestId("outcome-digest-reversals");
    expect(reversals).toHaveTextContent("2");
    expect(reversals).toHaveTextContent("1 of 4 verified outcomes reverted");
  });

  it("renders human interventions, rate, lead times, and reason breakdown", () => {
    render(<OutcomeDigestCard projectId="proj-1" report={sampleReport()} />);

    const interventions = screen.getByTestId("outcome-digest-interventions");
    expect(interventions).toHaveTextContent("5");
    expect(interventions).toHaveTextContent("Intervention rate37.5%");
    expect(interventions).toHaveTextContent("Wait time15m");
    expect(interventions).toHaveTextContent("Median lead30m");
    expect(interventions).toHaveTextContent("p95 lead1h 30m");

    const reasons = screen.getByTestId("outcome-digest-reasons");
    expect(reasons).toHaveTextContent("approved_once3");
    expect(reasons).toHaveTextContent("question_answered2");
  });

  it("renders unit-neutral per-billing-unit costs without summing mixed units and surfaces caveats", () => {
    render(<OutcomeDigestCard projectId="proj-1" report={sampleReport()} />);

    const cost = screen.getByTestId("outcome-digest-cost");
    expect(cost).toHaveTextContent("claude1.25 units");
    expect(cost).toHaveTextContent("codex0.75 units");
    // Mixed units (1.25 + 0.75 = 2.00) must NEVER be summed, and currency '$' must never be hardcoded.
    expect(cost.textContent).not.toContain("2.00");
    expect(cost.textContent).not.toContain("$");
    expect(cost).toHaveTextContent("mixed billing units are never summed");
    expect(cost).toHaveTextContent("Known tokens2.4M (6/8)");

    const caveats = screen.getByTestId("outcome-digest-caveats");
    expect(caveats).toHaveTextContent("Data caveats (3)");
    expect(within(caveats).getAllByRole("listitem")).toHaveLength(3);
    expect(caveats).toHaveTextContent("mixed_billing_units");
  });

  it("renders empty cost state, sub-0.0001 unit formatting, and hides immediately on null report", () => {
    const { rerender, container } = render(
      <OutcomeDigestCard
        projectId="proj-1"
        report={sampleReport({
          cost_micros_by_unit: {},
          known_cost_candidates: 0,
          known_token_candidates: 0,
          known_tokens_total: 0,
          partial_data_reasons: [],
        })}
      />,
    );
    expect(screen.getByTestId("outcome-digest-cost")).toHaveTextContent(
      "No recorded cost in this window.",
    );

    rerender(
      <OutcomeDigestCard
        projectId="proj-1"
        report={sampleReport({
          cost_micros_by_unit: { claude: 42 },
          known_cost_micros: 42,
          cost_per_verified_micros: 42,
          partial_cost_data: false,
          partial_data_reasons: [],
        })}
      />,
    );
    expect(screen.getByTestId("outcome-digest-cost")).toHaveTextContent("claude<0.0001 units");
    expect(screen.getByTestId("outcome-digest-cost")).toHaveTextContent("Per verified<0.0001 units");
    expect(screen.getByTestId("outcome-digest-cost").textContent).not.toContain(
      "incomplete cost data",
    );

    rerender(<OutcomeDigestCard projectId="proj-1" report={null} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("fetches with rolling window params, hides cleanly on 404, and recovers on non-404 Retry", async () => {
    const user = userEvent.setup();
    const fetcher = vi.fn().mockResolvedValueOnce(
      sampleReport({
        known_cost_micros: 2_000_000,
        cost_micros_by_unit: { claude: 2_000_000 },
        cost_per_verified_micros: 500_000,
        unknown_cost_candidates: 0,
        partial_cost_data: false,
        partial_data_reasons: [],
      }),
    );

    render(<OutcomeDigestCard projectId="proj-1" days={30} fetcher={fetcher} />);

    await screen.findByTestId("outcome-digest-card");
    expect(fetcher).toHaveBeenCalledTimes(1);
    const firstCall = fetcher.mock.calls[0];
    expect(firstCall).toBeDefined();
    const [pid, query] = firstCall as [string, { windowStartMs: number; windowEndMs: number }];
    expect(pid).toBe("proj-1");
    expect(query.windowEndMs - query.windowStartMs).toBe(30 * 24 * 60 * 60 * 1_000);
    expect(screen.getByTestId("outcome-digest-cost")).toHaveTextContent("Per verified0.50 units");
    expect(screen.queryByTestId("outcome-digest-caveats")).not.toBeInTheDocument();

    // 404 fails closed (hidden) and memoizes per session so remounting does not re-fire 404s.
    const fetcher404 = vi
      .fn()
      .mockRejectedValue(new ApiFailure("not_found", "Not found", 404));
    const first404 = render(
      <OutcomeDigestCard projectId="proj-1" fetcher={fetcher404} />,
    );
    await waitFor(() => expect(first404.container).toBeEmptyDOMElement());
    expect(fetcher404).toHaveBeenCalledTimes(1);
    first404.unmount();

    const second404 = render(
      <OutcomeDigestCard projectId="proj-1" fetcher={fetcher404} />,
    );
    await waitFor(() => expect(second404.container).toBeEmptyDOMElement());
    expect(fetcher404).toHaveBeenCalledTimes(1);
    second404.unmount();

    // Non-404 error shows alert and recovers on Retry.
    const fetcherRetry = vi
      .fn()
      .mockRejectedValueOnce(new ApiFailure("internal", "Temporary error", 500))
      .mockResolvedValueOnce(sampleReport({ partial_data_reasons: [] }));
    render(<OutcomeDigestCard projectId="proj-1" fetcher={fetcherRetry} />);
    const alert = await screen.findByTestId("outcome-digest-error");
    expect(alert).toHaveTextContent("Temporary error");
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(fetcherRetry).toHaveBeenCalledTimes(2));
    expect(screen.queryByTestId("outcome-digest-error")).not.toBeInTheDocument();
  });
});
