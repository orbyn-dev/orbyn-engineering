import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import type { TimelineEntry } from "../../../product/timeline/types";
import { ActivityPanel } from "./ActivityPanel";

const at = (seq: number, label: string, ts: string): TimelineEntry => ({ seq, ts, label, detail: null, tone: "neutral" });
const load = (timeline: TimelineEntry[]) =>
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, timeline } } }));
const labels = () => [...document.querySelectorAll(".timeline .timeline-label")].map((label) => label.textContent);

beforeEach(() => useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} }));

it("x-activity-empty: says No activity yet, with no filters, before the agent makes its first call", () => {
  render(<ActivityPanel threadId="t" />);
  expect(screen.getByText("No activity yet")).toBeInTheDocument();
  expect(screen.queryByRole("radiogroup", { name: "Activity filter" })).toBeNull();
  expect(document.querySelector(".timeline")).toBeNull();
});

it("x-activity-filtered: filters the calls by kind, the summary keeps counting every call, and a kind with no match says so", async () => {
  const user = userEvent.setup();
  load([
    at(1, "Tool: Read", "2026-01-01T00:00:01Z"),
    at(2, "Tool: command", "2026-01-01T00:00:10Z"),
    at(3, "Tool: command", "2026-01-01T00:00:48Z"),
  ]);
  render(<ActivityPanel threadId="t" />);
  const group = screen.getByRole("radiogroup", { name: "Activity filter" });
  expect([...group.querySelectorAll("[role=radio]")].map((radio) => radio.textContent)).toEqual(["All", "Commands", "Edits"]);
  expect(screen.getByRole("radio", { name: "All" })).toBeChecked();
  expect(document.querySelector(".activity-summary")).toHaveTextContent("3 calls · 47s");
  expect(labels()).toEqual(["Tool: command", "Tool: command", "Tool: Read"]);
  await user.click(screen.getByRole("radio", { name: "Commands" }));
  expect(screen.getByRole("radio", { name: "Commands" })).toBeChecked();
  expect(labels()).toEqual(["Tool: command", "Tool: command"]);
  expect(document.querySelector(".activity-summary")).toHaveTextContent("3 calls · 47s");
  await user.click(screen.getByRole("radio", { name: "Edits" }));
  expect(screen.getByText("Nothing matches this filter")).toBeInTheDocument();
  expect(document.querySelector(".timeline")).toBeNull();
});
