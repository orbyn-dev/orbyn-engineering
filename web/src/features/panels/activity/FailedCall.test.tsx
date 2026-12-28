import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { emptyLog } from "../../../product/timeline/projection";
import type { ThreadItem, TimelineEntry } from "../../../product/timeline/types";
import { api, ApiFailure } from "../api";
import { ActivityPanel, ActivityDestination } from "./ActivityPanel";
import { openActivityAt } from "./activityTarget";
import { evidenceFor } from "./evidence";

const LOG = '✗ e2e/login.spec.ts › returns to the page after sign-in\nExpected "/settings", received "/home"\n1 failed | 47 passed (48)';
const tool = (id: string, over: Partial<Extract<ThreadItem, { kind: "tool" }>>): ThreadItem => ({
  kind: "tool", key: `tool:r:${id}`, callId: id, seq: Number(id), runId: "r", ts: "2026-11-08T10:00:00Z", name: "Bash",
  args: JSON.stringify({ command: "npm test" }), output: "", result: "ok", done: true, endedAt: "2026-11-08T10:00:38Z", exitCode: 0, ...over,
});
const entry = (id: string): TimelineEntry => ({ seq: Number(id), ts: "2026-11-08T10:00:00Z", label: "Tool: Bash", detail: null, tone: "neutral", call: `tool:r:${id}` });
const load = (items: ThreadItem[]) =>
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, items, timeline: items.map((item) => entry(String(item.seq))) } } }));

beforeEach(() => {
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  useComposerChips.setState({ chips: {} });
  useUi.setState({ toasts: [] } as never);
});

afterEach(() => vi.restoreAllMocks());

const dropped = "[output not kept: this run has had many tools]";

async function openFailure(result: string | null, output = "") {
  const user = userEvent.setup();
  load([tool("2", { exitCode: 1, result, output })]);
  render(<ActivityPanel threadId="t" />);
  await user.click(screen.getByText("Show details"));
  await screen.findByRole("region", { name: "Call evidence" });
  return user;
}

it("shows both failures beyond the first batch of 534 calls without leaking placeholders", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(api, "threadItem");
  load(Array.from({ length: 534 }, (_, index) => tool(String(index + 1), {
    name: "Edit", args: "{}", outcome: index === 3 || index === 9 ? "failure" : "success",
    result: dropped, exitCode: null,
  })));
  render(<ActivityPanel threadId="t" />);
  expect(screen.getAllByText("Edit failed · file unknown")).toHaveLength(2);
  await user.click(screen.getByRole("radio", { name: "Failures" }));
  expect(screen.getByText("2 matching calls · 534 in thread")).toBeVisible();
  expect(screen.getAllByRole("listitem")).toHaveLength(2);
  await user.click(screen.getAllByText("Show details")[0]!);
  expect(await screen.findByText("Output wasn’t kept for this call. Cause unknown.")).toBeVisible();
  expect(screen.queryByText(dropped)).toBeNull();
  expect(screen.queryByRole("button", { name: /Copy|Draft/ })).toBeNull();
  expect(read).not.toHaveBeenCalled();
});

it("copies only visible output and prepares an unsent draft on the original thread", async () => {
  const user = await openFailure(LOG);
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  expect(screen.getByText("Failed · 38s · exit 1")).toBeVisible();
  expect(screen.getByText(/Expected "\/settings"/).closest("li")).toHaveAttribute("data-tone", "error");
  await user.click(screen.getByRole("button", { name: "Copy visible log" }));
  expect(write).toHaveBeenCalledWith(LOG);
  await user.click(screen.getByRole("button", { name: "Draft follow-up" }));
  expect(useComposerChips.getState().chips["t"]).toEqual([expect.objectContaining({ kind: "terminal", output: LOG, exitCode: 1, command: "Shell command failed · npm" })]);
});

it("distinguishes compact metadata from real output and redaction", async () => {
  const user = await openFailure(JSON.stringify({ output: dropped, files: [{ path: "app.ts" }], error: "No match" }));
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  expect(screen.getByText("Full output unavailable")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Copy summary" }));
  expect(write).toHaveBeenCalledWith("app.ts\nNo match");
  expect(screen.queryByRole("button", { name: "Copy visible log" })).toBeNull();
  expect(evidenceFor({ result: "[hidden]", output: LOG })).toEqual({ kind: "redacted" });
  expect(evidenceFor({ result: dropped, output: LOG })).toEqual({ kind: "log", text: LOG, truncated: false });
  expect(evidenceFor({ result: " ", output: LOG })).toEqual({ kind: "log", text: LOG, truncated: false });
  expect(evidenceFor({ result: JSON.stringify({ output: dropped }), output: "" })).toEqual({ kind: "missing" });
  expect(evidenceFor({ result: "only first line\n[cut off here; the full output is in the raw item]", output: "" }))
    .toEqual({ kind: "log", text: "only first line", truncated: true });
});

it("does not read until requested and refuses a reused call id from another run", async () => {
  const read = vi.spyOn(api, "threadItem").mockRejectedValueOnce(new ApiFailure("offline", "offline", 503))
    .mockResolvedValue({ item_id: "2", run_id: "other", raw: "other conversation" });
  const user = await openFailure(dropped);
  expect(read).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Inspect stored item" }));
  expect(read).toHaveBeenCalledWith("t", "2", expect.any(AbortSignal));
  await user.click(await screen.findByRole("button", { name: "Retry read" }));
  expect(await screen.findByText(/could not be matched/)).toBeVisible();
  expect(screen.queryByText(/other conversation/)).toBeNull();
  expect(read).toHaveBeenCalledTimes(2);
});

it("opens another exact event in a mounted panel even when the engine reuses an id", async () => {
  load([tool("1", { callId: "a", runId: "first-run", result: "first" }), tool("2", { callId: "a", runId: "second-run", result: "second" })]);
  render(<ActivityDestination threadId="t" />);
  for (const [seq, text] of [[1, "first"], [2, "second"]] as const) {
    act(() => openActivityAt("t", `${text}-run`, seq));
    await waitFor(() => expect(screen.getByText(text)).toBeVisible());
    expect(document.querySelector(`[data-activity-seq="${seq}"] .timeline-label`)).toHaveFocus();
    expect(screen.getByRole("button", { name: "Activity scope" })).toHaveTextContent("This run");
  }
});

it("relocates focus on Clear filter, Jump to live, and Inspect stored item without stealing external focus", async () => {
  const read = vi.spyOn(api, "threadItem").mockResolvedValue({ item_id: "70", run_id: "r", raw: "stored" });
  const user = userEvent.setup();
  load(Array.from({ length: 70 }, (_, i) => tool(String(i + 1), { exitCode: i === 69 ? 1 : 0, result: dropped })));
  render(<ActivityPanel threadId="t" initialSeq={1} />);

  const jump = screen.getByRole("button", { name: "Jump to live" });
  jump.focus();
  await user.click(jump);
  expect(document.querySelector("ol.timeline")).toHaveFocus();

  await user.type(screen.getByRole("searchbox", { name: "Search activity" }), "Bash");
  const external = document.createElement("button");
  document.body.append(external);
  try {
    external.focus();
    act(() => { screen.getByRole("button", { name: "Clear filter" }).click(); });
    expect(external).toHaveFocus();
  } finally {
    external.remove();
  }

  await user.type(screen.getByRole("searchbox", { name: "Search activity" }), "Bash");
  const clear = screen.getByRole("button", { name: "Clear filter" });
  clear.focus();
  await user.click(clear);
  expect(screen.getByRole("searchbox", { name: "Search activity" })).toHaveFocus();

  await user.click(screen.getAllByText("Show details")[0]!);
  const inspect = await screen.findByRole("button", { name: "Inspect stored item" });
  inspect.focus();
  await user.click(inspect);
  expect(read).toHaveBeenCalled();
  expect(screen.getByRole("region", { name: "Stored item" })).toHaveFocus();
});
