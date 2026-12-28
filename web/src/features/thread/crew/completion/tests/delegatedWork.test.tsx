import { render, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import {
  DelegatedWorkSection,
  G11ReplyFooter,
  delegatedWorkAttrs,
  delegatedWorkOf,
  delegatedWorkPanelText,
  delegatedWorkReplyText,
  delegatedWorkSegments,
  replyFooterTargetOf,
} from "../delegatedWork";

const openView = {
  delegated_work: {
    state: "work_remaining",
    at: "2026-12-16T10:42:00Z",
    running_workers: 1,
    waiting_workers: 1,
    open_tasks: 1,
    awaiting_verification: 1,
    blocked_tasks: 1,
    ready_tasks: 1,
    running_jobs: 1,
    queued_direct_messages: 1,
  },
};

function item(kind: string, key: string, role?: string, done?: boolean, runId?: string | null) {
  return { kind, key, role, done, runId };
}

describe("G11 delegated-work status (W5 raw contract shape)", () => {
  it("parses W5 counts/state, disjoint buckets, unknown reason and omits absent payloads", () => {
    const open = delegatedWorkOf(openView)!;
    expect(open.state).toBe("open");
    expect(open.rawState).toBe("work_remaining");
    expect(open.at).toBe("2026-12-16T10:42:00Z");
    expect(open.counts).toEqual({ runningWorkers: 1, waitingWorkers: 1, openTasks: 1, awaitingVerification: 1, blocked: 1, ready: 1, queuedDirectMessages: 1, runningJobs: 1 });
    expect(delegatedWorkOf({ delegated_work: { state: "complete", running_workers: 0 } })).toMatchObject({ state: "complete", rawState: "complete" });
    expect(delegatedWorkOf({ delegated_work: { state: "none", running_workers: 0 } })).toMatchObject({ state: "none", rawState: "none" });
    expect(delegatedWorkOf({ delegated_work: { state: "unknown", reason: "data_incomplete" } })).toMatchObject({ state: "unknown", rawState: "unknown", counts: null, unknownReason: "data_incomplete" });
    expect(delegatedWorkOf({ delegated_work: { state: "work_remaining", waiting_workers: 2, running_workers: 0 } })).toMatchObject({ state: "open", rawState: "work_remaining" });
    expect(delegatedWorkOf({})).toBeNull();
    expect(delegatedWorkOf({ delegated_work: null })).toBeNull();
  });

  it("renders exact copy in lead/W6 order with waiting workers and queued messages, zero omitted, never plain Done", () => {
    const open = delegatedWorkOf(openView)!;
    expect(delegatedWorkSegments(open.counts)).toEqual([
      "1 worker running", "1 worker waiting", "1 open task", "1 awaiting verification", "1 blocked task", "1 ready task", "1 queued message", "1 job running",
    ]);
    expect(delegatedWorkPanelText(open)).toBe("Work still open — 1 worker running · 1 worker waiting · 1 open task · 1 awaiting verification · 1 blocked task · 1 ready task · 1 queued message · 1 job running");
    expect(delegatedWorkReplyText(open)).toBe("Last reply finished · Work still open — 1 worker running · 1 worker waiting · 1 open task · 1 awaiting verification · 1 blocked task · 1 ready task · 1 queued message · 1 job running");
    expect(delegatedWorkReplyText(open)).not.toContain("+6 more");
    // Waiting workers alone still explain work_remaining; pluralization/order hold and zeros are omitted.
    const waitingOnly = delegatedWorkOf({ delegated_work: { state: "work_remaining", running_workers: 0, waiting_workers: 2, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0 } })!;
    expect(delegatedWorkSegments(waitingOnly.counts)).toEqual(["2 workers waiting"]);
    expect(delegatedWorkReplyText(waitingOnly)).toBe("Last reply finished · Work still open — 2 workers waiting");
    expect(delegatedWorkPanelText(delegatedWorkOf({ delegated_work: { state: "work_remaining" } })!)).toBe("Work still open — counts not reported");
    expect(delegatedWorkReplyText(delegatedWorkOf({ delegated_work: { state: "complete" } })!)).toBe("Last reply finished · All delegated work finished and verified");
    expect(delegatedWorkPanelText(delegatedWorkOf({ delegated_work: { state: "complete" } })!)).toBe("All delegated work finished and verified");
    expect(delegatedWorkReplyText(delegatedWorkOf({ delegated_work: { state: "none" } })!)).toBe("Last reply finished · No delegated work");
    expect(delegatedWorkPanelText(delegatedWorkOf({ delegated_work: { state: "none" } })!)).toBe("No delegated work");
    expect(delegatedWorkReplyText(delegatedWorkOf({ delegated_work: { state: "unknown", reason: "data_incomplete" } })!)).toBe("Last reply finished · Delegated work state unknown");
    expect(delegatedWorkPanelText(delegatedWorkOf({ delegated_work: { state: "unknown", reason: "data_incomplete" } })!)).toBe("Delegated work state unknown");
    for (const text of [delegatedWorkPanelText(open), delegatedWorkReplyText(open), delegatedWorkReplyText(delegatedWorkOf({ delegated_work: { state: "complete" } })!)]) {
      expect(text).not.toMatch(/\bDone\b/);
    }
  });

  it("exposes raw W5 states/counts in hooks, shared across surfaces, omitted when unknown", () => {
    const open = delegatedWorkOf(openView)!;
    const reply = delegatedWorkAttrs(open, "reply");
    const session = delegatedWorkAttrs(open, "session");
    expect(reply["data-g11-reply-status"]).toBe("true");
    expect(reply["data-g11-surface"]).toBe("reply");
    expect(session["data-g11-session-status"]).toBe("true");
    expect(session["data-g11-surface"]).toBe("session");
    expect(reply["data-delegated-work"]).toBe("work_remaining");
    expect(reply["data-delegated-work-state"]).toBe("work_remaining");
    expect(reply["data-g11-state"]).toBe("open");
    expect(reply["data-g11-counts"]).toBe(session["data-g11-counts"]);
    expect(JSON.parse(reply["data-g11-counts"]!)).toEqual({
      running_workers: 1, waiting_workers: 1, open_tasks: 1, awaiting_verification: 1, blocked_tasks: 1, ready_tasks: 1, queued_direct_messages: 1, running_jobs: 1,
    });
    expect(reply["data-g11-workers-running"]).toBe("1");
    expect(reply["data-g11-waiting-workers"]).toBe("1");
    expect(reply["data-g11-open-tasks"]).toBe("1");
    expect(reply["data-g11-awaiting-verification"]).toBe("1");
    expect(reply["data-g11-blocked"]).toBe("1");
    expect(reply["data-g11-ready"]).toBe("1");
    expect(reply["data-g11-queued"]).toBe("1");
    expect(reply["data-g11-jobs"]).toBe("1");
    expect(reply["data-g11-at"]).toBe("2026-12-16T10:42:00Z");
    const unknown = delegatedWorkOf({ delegated_work: { state: "unknown", reason: "data_incomplete" } })!;
    const attrs = delegatedWorkAttrs(unknown, "session");
    expect(attrs["data-delegated-work"]).toBe("unknown");
    expect(attrs["data-g11-state"]).toBe("unknown");
    expect(attrs["data-g11-counts"]).toBeUndefined();
    expect(attrs["data-g11-workers-running"]).toBeUndefined();
    expect(attrs["data-g11-unknown-reason"]).toBe("data_incomplete");
    const complete = delegatedWorkAttrs(delegatedWorkOf({ delegated_work: { state: "complete", running_workers: 0 } })!, "reply");
    expect(complete["data-delegated-work"]).toBe("complete");
    expect(JSON.parse(complete["data-g11-counts"]!)).toMatchObject({ running_workers: 0 });
  });

  it("attaches the reply footer to the latest finished Chief reply; no footer while streaming or after a newer user turn", () => {
    const status = delegatedWorkOf({ delegated_work: { state: "work_remaining", running_workers: 1 } })!;
    const done = [item("message", "u1", "user", true, "r-1"), item("message", "a1", "assistant", true, "r-1"), item("tool", "t1")];
    expect(replyFooterTargetOf(done, status)).toEqual({ itemKey: "a1", runId: "r-1" });
    expect(replyFooterTargetOf(done, status, true)).toBeNull();
    expect(replyFooterTargetOf([item("message", "u1", "user", true, "r-1"), item("message", "a1", "assistant", false, "r-1")], status)).toBeNull();
    expect(replyFooterTargetOf([item("message", "a1", "assistant", true, "r-1"), item("message", "u2", "user", true, "r-2")], status)).toBeNull();
    expect(replyFooterTargetOf([], status)).toBeNull();
  });

  it("renders reply footer and Session section with the same derived copy/counts and no plain Done", () => {
    const open = delegatedWorkOf(openView)!;
    const { container } = render(<G11ReplyFooter status={open} replyKey="a1" replyRunId="r-done" />);
    const footer = container.querySelector('[data-g11-reply-status]')!;
    expect(footer).toHaveAttribute("data-g11-state", "open");
    expect(footer).toHaveAttribute("data-delegated-work", "work_remaining");
    expect(footer).toHaveAttribute("data-g11-reply-key", "a1");
    expect(footer).toHaveAttribute("data-g11-reply-run", "r-done");
    expect(within(footer as HTMLElement).getByText("Last reply finished · Work still open — 1 worker running · 1 worker waiting")).toBeInTheDocument();
    expect(footer).not.toHaveTextContent(/\+\d+ more/);
    expect(within(footer as HTMLElement).getByRole("button", { name: "All 8 counts" })).toHaveAttribute("aria-expanded", "false");
    const { container: panel } = render(<DelegatedWorkSection view={openView} />);
    const section = panel.querySelector('[data-g11-session-status]')!;
    expect(section).toHaveAttribute("data-g11-state", "open");
    expect(section).toHaveAttribute("data-delegated-work", "work_remaining");
    expect(section.getAttribute("data-g11-counts")).toBe(footer.getAttribute("data-g11-counts"));
    expect(within(section as HTMLElement).getByText("Delegated work")).toBeInTheDocument();
    expect(within(section as HTMLElement).getByText(/^Work still open — 1 worker running · 1 worker waiting · 1 open task · 1 awaiting verification/)).toBeInTheDocument();
    expect(section).not.toHaveTextContent(/disjoint; zero counts/i);
    expect(section.querySelector(".crew-g11-detail")).toBeNull();
    const complete = render(<DelegatedWorkSection view={{ delegated_work: { state: "complete", running_workers: 0 } }} />);
    expect(within(complete.container).getByText("All delegated work finished and verified")).toBeInTheDocument();
    const none = render(<DelegatedWorkSection view={{ delegated_work: { state: "none", running_workers: 0 } }} />);
    expect(within(none.container).getByText("No delegated work")).toBeInTheDocument();
    const unknown = render(<DelegatedWorkSection view={{ delegated_work: { state: "unknown", reason: "data_incomplete" } }} />);
    expect(within(unknown.container).getByText(/^Delegated work state unknown/)).toBeInTheDocument();
    expect(within(unknown.container).getByText(/Reason: required data is incomplete or truncated/)).toBeInTheDocument();
    expect(render(<DelegatedWorkSection view={{}} />).container.firstChild).toBeNull();
  });

  it("UX-165 & UX-166: expands open counts inline, shows a distinct complete indicator, keeps none hidden and unknown separate", async () => {
    const user = userEvent.setup();
    const openSession = vi.fn();

    const complete = delegatedWorkOf({ delegated_work: { state: "complete", running_workers: 0 } })!;
    const completeRender = render(<G11ReplyFooter status={complete} replyKey="a1" replyRunId="r-1" onOpenSession={openSession} />);
    const completeFooter = completeRender.container.querySelector('[data-g11-reply-status]') as HTMLElement;
    expect(completeFooter).toHaveAttribute("role", "status");
    expect(completeFooter).toHaveAttribute("data-g11-state", "complete");
    expect(completeFooter).toHaveAttribute("data-delegated-work", "complete");
    expect(within(completeFooter).getByText("Last reply finished · All delegated work finished and verified")).toBeVisible();
    expect(completeFooter.textContent).not.toMatch(/\bDone\b/);
    expect(completeFooter.querySelector("svg")).not.toBeNull();
    await user.click(within(completeFooter).getByRole("button", { name: "Session details" }));
    expect(openSession).toHaveBeenCalledTimes(1);

    const none = delegatedWorkOf({ delegated_work: { state: "none", running_workers: 0 } })!;
    expect(render(<G11ReplyFooter status={none} replyKey="a1" replyRunId="r-1" onOpenSession={openSession} />).container).toBeEmptyDOMElement();

    const open = delegatedWorkOf(openView)!;
    const openRender = render(<G11ReplyFooter status={open} replyKey="a1" replyRunId="r-open" onOpenSession={openSession} />);
    const toggle = within(openRender.container).getByRole("button", { name: "All 8 counts" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(toggle).toHaveFocus();
    const list = within(openRender.container).getByRole("list", { name: "Open delegated work counts" });
    expect(list).toHaveAttribute("data-g11-breakdown-for", "a1");
    expect(within(list).getAllByRole("listitem").map((el) => el.textContent)).toEqual([
      "1 worker running", "1 worker waiting", "1 open task", "1 awaiting verification",
      "1 blocked task", "1 ready task", "1 queued message", "1 job running",
    ]);
    await user.click(within(openRender.container).getByRole("button", { name: "Hide counts" }));
    expect(within(openRender.container).queryByRole("list", { name: "Open delegated work counts" })).toBeNull();
    expect(within(openRender.container).getByRole("button", { name: "All 8 counts" })).toHaveFocus();
    await user.click(within(openRender.container).getByRole("button", { name: "Session details" }));
    expect(openSession).toHaveBeenCalledTimes(2);

    const unknown = delegatedWorkOf({ delegated_work: { state: "unknown", reason: "data_incomplete" } })!;
    const unknownRender = render(<G11ReplyFooter status={unknown} replyKey="a2" replyRunId="r-unk" onOpenSession={openSession} />);
    expect(within(unknownRender.container).getByText("Last reply finished · Delegated work state unknown")).toBeVisible();
    expect(unknownRender.container.querySelector('[data-g11-state="unknown"]')).not.toBeNull();
    await user.click(within(unknownRender.container).getByRole("button", { name: "Session details" }));
    expect(openSession).toHaveBeenCalledTimes(3);
  });
});
