import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import { DirectStopNotice } from "../DirectStopNotice";
import { StoppedRunCard } from "../StoppedRunCard";
import { clearLiveHumanStopsForTest, markLiveHumanStop } from "../liveStop";

const continuous = (): CrewPolicyRead => ({
  saved_policy: { mode: "continuous", version: 2 },
  effective_policy: { mode: "continuous", version: 2 },
  fallback: false,
  turn_budget: 20,
  chief_wake_ceiling: 4,
});

const worker = {
  last_activity_at: "2026-12-14T10:43:00Z",
  context_percent: 51,
  cumulative_tokens: BigInt(5_800_000),
};

afterEach(() => clearLiveHumanStopsForTest());

describe("Order 5 S2 direct stopped labels", () => {
  it("shows the live human-stop label with the reload caveat, policy and worker readings", () => {
    markLiveHumanStop("t1", "u2");
    render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Retired" policy={continuous()} worker={worker} contextPercent={51} />);
    const note = screen.getByRole("status", { name: "Stopped bot" });
    expect(note).toHaveAttribute("data-stop-label", "stopped_by_you");
    expect(note).toHaveAttribute("data-stop-caveat", "true");
    expect(note).toHaveTextContent("Stopped · Changes kept");
    expect(note).toHaveTextContent("Stop label: Stopped · Stopped by you");
    expect(note).toHaveTextContent("shown while live; after reload a bare Stopped is not distinguishable without a closed cause");
    expect(note).toHaveTextContent("Stop ended the active run; recorded changes, checks and receipts are kept.");
    expect(note).toHaveTextContent("Policy: Continuous, no turn limit");
    expect(note).toHaveTextContent("design-ahead read projection");
    expect(note).toHaveTextContent("Last activity");
    expect(note).toHaveTextContent("Context 51%");
    expect(note).toHaveTextContent("Cumulative usage 5,800,000 tokens");
    expect(note).toHaveTextContent("Replacement attempts are never used automatically.");
    expect(note).not.toHaveTextContent("Verified on this device");
  });

  it("after reload falls back to generic Stopped with the caveat when only a stopped code remains", () => {
    render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Retired" stopCode="stopped" policy={continuous()} />);
    const note = screen.getByRole("status", { name: "Stopped bot" });
    expect(note).toHaveAttribute("data-stop-label", "stopped");
    expect(note).toHaveTextContent("Stop label: Stopped (after reload a bare Stopped is not distinguishable without a closed cause)");
    expect(note).not.toHaveTextContent("Stopped by you");
    expect(note).toHaveTextContent("Context Unknown");
    expect(note).toHaveTextContent("Cumulative usage Unknown");
  });

  it("accepts a closed P0 human-stop code without the live observation and never invents a stop for a running bot", () => {
    const { rerender } = render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Retired" stopCode="stopped_by_you" policy={continuous()} />);
    expect(screen.getByRole("status", { name: "Stopped bot" })).toHaveTextContent("Stop label: Stopped · Stopped by you");
    expect(screen.getByRole("status", { name: "Stopped bot" })).toHaveAttribute("data-stop-caveat", "true");

    rerender(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Building" policy={continuous()} />);
    expect(screen.queryByRole("status", { name: "Stopped bot" })).toBeNull();
  });


  it("does not show the stopped-bot notice for a paused-at-turn-budget worker", () => {
    render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Paused" stopCode="turn_budget" policy={continuous()} />);
    expect(screen.queryByRole("status", { name: "Stopped bot" })).toBeNull();
  });

  it("shows Failed with its danger heading only for a failed stop", () => {
    render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Failed" stopCode="failed" policy={continuous()} />);
    const note = screen.getByRole("status", { name: "Stopped bot" });
    expect(note).toHaveTextContent("Failed · Changes kept");
    expect(note).toHaveTextContent("Stop label: Failed");
    expect(note).not.toHaveTextContent("after reload a bare Stopped");
  });
});

describe("Order 5 S2 cancelled run row", () => {
  it("keeps changes with the reload caveat, G4 copy, policy and actions", () => {
    const onReview = vi.fn();
    const onChecks = vi.fn();
    render(<StoppedRunCard policy={continuous()} onReviewChanges={onReview} onViewChecks={onChecks} />);
    const row = screen.getByRole("status", { name: "Stopped run · Changes kept" });
    expect(row).toHaveAttribute("data-run-state", "stopped-changes-kept");
    expect(row).toHaveTextContent("Stopped · Changes kept");
    expect(row).toHaveTextContent("Stop label: Stopped (after reload a bare Stopped is not distinguishable without a closed cause)");
    expect(row).toHaveTextContent("Stop ended the active run; recorded changes, checks and receipts are kept.");
    expect(row).toHaveTextContent("Builder stopped before verification. The local edits are still in your checkout. Nothing is marked verified.");
    expect(row).toHaveTextContent("Policy: Continuous · no turn limit");
    expect(row).toHaveTextContent("design-ahead read projection");
    fireEvent.click(screen.getByRole("button", { name: "Review changes" }));
    expect(onReview).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "View checks" }));
    expect(onChecks).toHaveBeenCalled();
  });

  it("uses the live human-stop label when observed and keeps the caveat", () => {
    render(<StoppedRunCard policy={continuous()} targetName="U2" liveHumanStop />);
    const row = screen.getByRole("status", { name: "Stopped run · Changes kept" });
    expect(row).toHaveTextContent("Stop label: Stopped · Stopped by you (live; after reload a bare Stopped is not distinguishable without a closed cause).");
    expect(row).toHaveTextContent("U2 stopped before verification.");
  });
});
