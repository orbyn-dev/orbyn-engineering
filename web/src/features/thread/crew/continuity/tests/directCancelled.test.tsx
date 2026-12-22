import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import { DirectStopNotice } from "../DirectStopNotice";
import { StoppedRunCard } from "../StoppedRunCard";
import { clearLiveHumanStop, clearLiveHumanStopsForTest, markLiveHumanStop } from "../liveStop";
import { auditA11y } from "../../../../crew/shared/a11yAudit.test-support";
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
  it("shows the live human-stop label with the reload caveat, policy and worker readings inside collapsible Details", () => {
    markLiveHumanStop("t1", "u2");
    const { container } = render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Retired" policy={continuous()} worker={worker} contextPercent={51} />);
    const note = screen.getByRole("status", { name: "Stopped bot" });
    expect(note).toHaveAttribute("data-run-state", "stopped-changes-kept");
    expect(note).toHaveAttribute("data-stop-label", "stopped_by_you");
    expect(note).toHaveAttribute("data-stop-caveat", "true");
    expect(note).toHaveTextContent("Stopped · Changes kept");
    const details = container.querySelector("details.cng-stopnote-details") as HTMLDetailsElement | null;
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);
    expect(auditA11y(container)).toEqual([]);
    fireEvent.click(screen.getByText("Details"));
    expect(details?.open).toBe(true);
    expect(auditA11y(container)).toEqual([]);
    expect(note).toHaveTextContent("Stop label: Stopped · Stopped by you");
    expect(note).toHaveTextContent("shown during the live session; after reload, a generic Stopped label is shown unless a specific stop cause was saved");
    expect(note).not.toHaveTextContent(/live copy|closed cause|bare Stopped/);
    expect(note).toHaveTextContent("Stop ended the active run; recorded changes, checks and receipts are kept.");
    expect(note).toHaveTextContent("Policy: Continuous, no turn limit");
    expect(note).not.toHaveTextContent("design-ahead read projection");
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
    expect(note).toHaveTextContent("Stop label: Stopped (after reload, a generic Stopped label is shown unless a specific stop cause was saved)");
    expect(note).not.toHaveTextContent("Stopped by you");
    expect(note).toHaveTextContent("Context Unknown");
    expect(note).toHaveTextContent("Cumulative usage Unknown");
  });
  it("accepts a closed P0 human-stop code without the live observation and never invents a stop for a running bot", () => {
    const { rerender } = render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Retired" stopCode="stopped_by_you" policy={continuous()} />);
    const closed = screen.getByRole("status", { name: "Stopped bot" });
    expect(closed).toHaveTextContent("Stop label: Stopped · Stopped by you");
    // A closed stopped_by_you code is distinguishable on reload: no live-only caveat.
    expect(closed).toHaveAttribute("data-stop-caveat", "false");
    expect(closed).not.toHaveTextContent("after reload");
    rerender(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Building" policy={continuous()} />);
    expect(screen.queryByRole("status", { name: "Stopped bot" })).toBeNull();
  });
  it("does not show the stopped-bot notice for a paused-at-turn-budget worker", () => {
    render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Paused" stopCode="turn_budget" policy={continuous()} />);
    expect(screen.queryByRole("status", { name: "Stopped bot" })).toBeNull();
  });
  it("does not render the stopped notice for the real P0 paused-at-budget label, even with a stale live mark", () => {
    markLiveHumanStop("t1", "u2");
    const { rerender } = render(<DirectStopNotice threadId="t1" botId="u2" botState="paused" statusLabel="Stopped · turn budget" stopCode="turn_budget" policy={continuous()} />);
    expect(screen.queryByRole("status", { name: "Stopped bot" })).toBeNull();
    rerender(<DirectStopNotice threadId="t1" botId="u2" botState="paused" statusLabel="Stopped · turn budget" stopCode={null} policy={continuous()} />);
    expect(screen.queryByRole("status", { name: "Stopped bot" })).toBeNull();
  });
  it("shows Failed with its danger heading only for a failed stop", () => {
    render(<DirectStopNotice threadId="t1" botId="u2" statusLabel="Failed" stopCode="failed" policy={continuous()} />);
    const note = screen.getByRole("status", { name: "Stopped bot" });
    expect(note).toHaveTextContent("Failed · Changes kept");
    expect(note).toHaveTextContent("Stop label: Failed");
    expect(note).toHaveTextContent("The run ended with Failed; recorded changes, checks and receipts are kept.");
    expect(note).not.toHaveTextContent("Stop ended the active run");
    expect(note).not.toHaveTextContent("after reload");
  });
});
  it("real direct-bot payload: live observation overrides the generic stopped code and survives only while live", () => {
    markLiveHumanStop("t1", "u2");
    const { container, unmount } = render(<DirectStopNotice threadId="t1" botId="u2" botState="retired" statusLabel="Stopped" stopCode="stopped" policy={continuous()} />);
    const liveNote = screen.getByRole("status", { name: "Stopped bot" });
    expect(liveNote).toHaveAttribute("data-stop-label", "stopped");
    expect(liveNote).toHaveTextContent("Stop label: Stopped · Stopped by you (shown during the live session; after reload, a generic Stopped label is shown unless a specific stop cause was saved)");
    expect(auditA11y(container)).toEqual([]);
    unmount();
    // After reload (no live observation) the same real payload is generic Stopped + reload caveat.
    clearLiveHumanStopsForTest();
    render(<DirectStopNotice threadId="t1" botId="u2" botState="retired" statusLabel="Stopped" stopCode="stopped" policy={continuous()} />);
    const reload = screen.getByRole("status", { name: "Stopped bot" });
    expect(reload).toHaveTextContent("Stop label: Stopped (after reload, a generic Stopped label is shown unless a specific stop cause was saved)");
    expect(reload).not.toHaveTextContent("Stopped by you");
  });
  it("does not apply a live human label while the bot is running; a later automatic stop without live is not human", () => {
    markLiveHumanStop("t1", "u2");
    const { rerender } = render(<DirectStopNotice threadId="t1" botId="u2" botState="executing" statusLabel="Working" stopCode={null} policy={continuous()} />);
    expect(screen.queryByRole("status", { name: "Stopped bot" })).toBeNull();
    // Clear when Continue/new launch takes the bot live; a later automatic `stopped` must not be human.
    clearLiveHumanStop("t1", "u2");
    rerender(<DirectStopNotice threadId="t1" botId="u2" botState="retired" statusLabel="Stopped" stopCode="stopped" policy={continuous()} />);
    const auto = screen.getByRole("status", { name: "Stopped bot" });
    expect(auto).toHaveTextContent("Stop label: Stopped (after reload, a generic Stopped label is shown unless a specific stop cause was saved)");
    expect(auto).not.toHaveTextContent("Stopped by you");
  });
describe("Order 5 S2 cancelled run row", () => {
  it("renders a compact summary with inline actions and keeps caveat, G4 copy, and policy in collapsible Details", () => {
    const onReview = vi.fn();
    const onChecks = vi.fn();
    const { container } = render(<StoppedRunCard policy={continuous()} onReviewChanges={onReview} onViewChecks={onChecks} />);
    const row = screen.getByRole("status", { name: "Stopped run · Changes kept" });
    expect(row).toHaveAttribute("data-run-state", "stopped-changes-kept");
    expect(row).toHaveAttribute("data-stop-caveat", "true");
    expect(row).toHaveTextContent("Stopped · Changes kept");
    expect(row).toHaveTextContent("Builder stopped before verification · edits kept");
    expect(row).not.toHaveTextContent("design-ahead read projection");

    const details = container.querySelector("details.cng-cancelled-details") as HTMLDetailsElement | null;
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);
    expect(screen.getByText("Details")).toBeVisible();

    fireEvent.click(screen.getByText("Details"));
    expect(details?.open).toBe(true);
    expect(row).toHaveTextContent("Stop label: Stopped (after reload, a generic Stopped label is shown unless a specific stop cause was saved)");
    expect(row).toHaveTextContent("Stop ended the active run; recorded changes, checks and receipts are kept.");
    expect(row).toHaveTextContent("The local edits are still in your checkout. Nothing is marked verified.");
    expect(row).toHaveTextContent("Policy: Continuous · no turn limit");

    fireEvent.click(screen.getByRole("button", { name: "Review changes" }));
    expect(onReview).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "View checks" }));
    expect(onChecks).toHaveBeenCalled();
  });
  it("uses the live human-stop label when observed and keeps the caveat in Details", () => {
    render(<StoppedRunCard policy={continuous()} targetName="U2" liveHumanStop />);
    const row = screen.getByRole("status", { name: "Stopped run · Changes kept" });
    expect(row).toHaveTextContent("U2 stopped before verification · edits kept");
    fireEvent.click(screen.getByText("Details"));
    expect(row).toHaveTextContent("Stop label: Stopped · Stopped by you (shown during the live session; after reload, a generic Stopped label is shown unless a specific stop cause was saved).");
  });
  it("uses closed stopped_by_you without a live caveat, and generic Stopped otherwise", () => {
    const { rerender } = render(<StoppedRunCard policy={continuous()} stopCode="stopped_by_you" />);
    const closed = screen.getByRole("status", { name: "Stopped run · Changes kept" });
    expect(closed).toHaveAttribute("data-stop-caveat", "false");
    fireEvent.click(screen.getByText("Details"));
    expect(closed).toHaveTextContent("Stop label: Stopped · Stopped by you.");
    expect(closed).not.toHaveTextContent("after reload");
    rerender(<StoppedRunCard policy={continuous()} stopCode="stopped" />);
    const generic = screen.getByRole("status", { name: "Stopped run · Changes kept" });
    expect(generic).toHaveAttribute("data-stop-caveat", "true");
    expect(generic).toHaveTextContent("Stop label: Stopped (after reload, a generic Stopped label is shown unless a specific stop cause was saved).");
  });
  it("passes the a11y audit both collapsed and expanded", () => {
    const { container } = render(<StoppedRunCard policy={continuous()} onReviewChanges={() => {}} onViewChecks={() => {}} />);
    expect(auditA11y(container)).toEqual([]);
    fireEvent.click(screen.getByText("Details"));
    expect(auditA11y(container)).toEqual([]);
  });
});
