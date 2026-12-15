import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { AgUiEvent, JsonValue, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { BotResultRow } from "./BotResultRow";

const rawReview = '{"verdict":"approve","summary":"Looks good."}';
const fallback = "Fallback assistant message";

function renderResult(fields: Record<string, JsonValue>) {
  const event = (seq: number, event: AgUiEvent): WireThreadEvent => ({
    seq, thread_id: "t", run_id: "r", ts: "2026-12-13T00:00:00Z", event,
  });
  const messageId = "crew-bot-fallback";
  const initial = applyEvents("t", emptyLog, [event(1, {
    type: "CUSTOM", name: "crew.bot_result",
    value: {
      messageId, taskId: "task1", botId: "review", role: "reviewer", botName: "Reviewer",
      status: "Done", summary: rawReview, ...fields,
    },
  })]);
  const log = applyEvents("t", initial, [
    event(2, {type: "TEXT_MESSAGE_START", messageId, role: "assistant"}),
    event(3, {type: "TEXT_MESSAGE_CONTENT", messageId, delta: fallback}),
    event(4, {type: "TEXT_MESSAGE_END", messageId}),
  ]);
  expect(log.items).toHaveLength(1);
  const result = log.items[0];
  if (result?.kind !== "bot_result") throw new Error("Missing projected result.");
  render(<BotResultRow item={result} />);
  expect(screen.queryByText(fallback)).toBeNull();
  return {result, entry: log.timeline[0]};
}

describe("Team review in the projected bot result", () => {
  it("keeps a completed builder summary alongside the independent review requirement", () => {
    const {entry} = renderResult({
      botId: "build", botName: "Builder", role: "builder", summary: "Updated the project setting.",
      reviewRequired: true, reviewerBotId: "qa",
    });
    expect(screen.getByText("Done")).toBeVisible();
    expect(screen.getByText("Updated the project setting.")).toBeVisible();
    expect(screen.getByRole("status", {name: "Review required"})).toHaveTextContent("Independent review by @qa before closing.");
    expect(entry?.tone).toBe("attention");
  });

  it("shows the unverified warning even for Done, without making the raw approval primary", async () => {
    const warning = "No independent reviewer available. Work remains unverified.";
    const {result, entry} = renderResult({
      reviewWarning: warning, reviewRequired: true, reviewDecision: "Independent review approved.",
    });
    expect(result.summary).toBe(rawReview);
    expect(screen.getByText("Done")).toBeVisible();
    expect(screen.getByRole("status", {name: "Unverified"})).toHaveTextContent(warning);
    expect(screen.queryByText("Independent review approved.")).toBeNull();
    expect(entry).toMatchObject({detail: warning, tone: "attention"});
    expect(screen.getByText(rawReview)).not.toBeVisible();
    await userEvent.click(screen.getByText("Original summary"));
    expect(screen.getByText(rawReview)).toBeVisible();
  });

  it("surfaces unverified failure even without a separate run error", () => {
    const warning = "IndependentReviewGate: unverified. The checkout verification timed out.";
    const {entry} = renderResult({reviewWarning: warning, reviewRequired: true, status: "Failed"});
    expect(screen.getByText("Failed")).toBeVisible();
    expect(screen.getByRole("status", {name: "Unverified"})).toHaveTextContent(warning);
    expect(screen.getByText(rawReview)).not.toBeVisible();
    expect(entry).toMatchObject({detail: warning, tone: "error"});
  });

  it.each(["Changes requested. Add a test.", "Independent review approved. All keyed checks passed."])(
    "uses the service decision as the visible result: %s", (reviewDecision) => {
      const {result, entry} = renderResult({reviewDecision});
      expect(result.summary).toBe(rawReview);
      expect(screen.getByText(reviewDecision)).toBeVisible();
      expect(screen.getByText(rawReview)).not.toBeVisible();
      expect(entry?.detail).toBe(reviewDecision);
    },
  );

  it("ignores malformed review fields and never promotes a JSON verdict or unknown status", () => {
    const {result} = renderResult({
      status: "unknown", reviewRequired: "true", reviewWarning: [], reviewerBotId: 123,
      reviewDecision: "Independent review approved.",
    });
    expect(result).toMatchObject({reviewRequired: false, reviewWarning: null, reviewerBotId: null, reviewDecision: null});
    expect(screen.getByRole("status", {name: "Unverified"})).toBeVisible();
    expect(screen.queryByText("Independent review approved.")).toBeNull();
    expect(screen.getByText(rawReview)).not.toBeVisible();
  });

  it("renders a warning as plain text and retains the failed builder’s separate error", () => {
    const warning = "Unverified. Review [the result](https://example.org) separately.";
    renderResult({status: "Failed", role: "builder", summary: null, error: "Build interrupted.", reviewWarning: warning});
    expect(screen.getByRole("alert")).toHaveTextContent("Build interrupted.");
    expect(screen.getByRole("status", {name: "Unverified"})).toHaveTextContent(warning);
    expect(screen.queryByRole("link")).toBeNull();
  });
});
