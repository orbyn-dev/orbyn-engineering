import { render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CrewTaskLedgerLine } from "../../../../generated/CrewTaskLedgerLine";
import { ledgerWords } from "./model";
import { RestartHistory } from "./RestartHistory";

const line = (over: Partial<CrewTaskLedgerLine> & { id: number }): CrewTaskLedgerLine => ({ at: "2026-11-30T14:21:00", kind: "resumed", ...over });
const page = (lines: CrewTaskLedgerLine[], next?: number) => new Response(JSON.stringify({ task_id: "task-1", lines, total: lines.length, next_offset: next ?? null }), { status: 200 });

afterEach(() => vi.unstubAllGlobals());

describe("the words of a restart-history line", () => {
  it("words each kind as the design writes it", () => {
    expect(ledgerWords({ kind: "resumed", round: 3 })).toBe("Resumed after a restart from round 3.");
    expect(ledgerWords({ kind: "restart_stopped", why: "already_resumed" })).toBe("Stopped after a second restart. A task resumes once.");
    expect(ledgerWords({ kind: "restart_stopped", why: "reviewer" })).toBe("Stopped after a restart. A review does not resume.");
    expect(ledgerWords({ kind: "restart_stopped", why: "not_resumable" })).toBe("Stopped after a restart. This task cannot be resumed.");
    expect(ledgerWords({ kind: "restart_stopped", why: "send_failed" })).toBe("Stopped after a restart. The resume could not be sent.");
    expect(ledgerWords({ kind: "cancelled" })).toBe("Cancelled.");
    expect(ledgerWords({ kind: "rerun_checks_done" })).toBe("Checks re-run.");
    expect(ledgerWords({ kind: "stop_retried" })).toBe("Stop retried.");
  });

  it("rounds downtime to whole minutes and says under a minute", () => {
    expect(ledgerWords({ kind: "downtime_excused", secs: 754 })).toBe("13 min of downtime not counted.");
    expect(ledgerWords({ kind: "downtime_excused", secs: 20 })).toBe("Under a minute of downtime not counted.");
    expect(ledgerWords({ kind: "downtime_excused" })).toBeNull();
  });

  it("draws nothing for a kind this build does not know", () => {
    expect(ledgerWords({ kind: "mystery" })).toBeNull();
  });
});

describe("Restart history on the task zoom", () => {
  it("asks for the task's own ledger and lists its lines oldest first, with a time and the words", async () => {
    const fetch = vi.fn(async () => page([line({ id: 1, round: 3 }), line({ id: 2, kind: "downtime_excused", secs: 600, at: "2026-11-30T14:22:00" })]));
    vi.stubGlobal("fetch", fetch);
    render(<RestartHistory id="task-1" />);
    const section = await screen.findByRole("region", { name: "Restart history" });
    const rows = within(section).getAllByRole("listitem");
    expect(rows).toHaveLength(2);
    expect(rows[0]).toHaveTextContent("14:21");
    expect(rows[0]).toHaveTextContent("Resumed after a restart from round 3.");
    expect(rows[1]).toHaveTextContent("14:22");
    expect(rows[1]).toHaveTextContent("10 min of downtime not counted.");
    expect(String((fetch.mock.calls[0] as unknown[])[0])).toBe("/api/crew/tasks/task-1/ledger?limit=100&offset=0");
  });

  it("draws the second-restart stop under the resume", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => page([line({ id: 1, round: 3 }), line({ id: 2, kind: "restart_stopped", why: "already_resumed" })])));
    render(<RestartHistory id="task-1" />);
    const section = await screen.findByRole("region", { name: "Restart history" });
    expect(within(section).getAllByRole("listitem")[1]).toHaveTextContent("Stopped after a second restart. A task resumes once.");
    expect(section).not.toHaveTextContent("Crew");
  });

  it("follows next_offset to the next page", async () => {
    const fetch = vi.fn(async (input: RequestInfo | URL) =>
      String(input).endsWith("offset=0") ? page([line({ id: 1, round: 2 })], 1) : page([line({ id: 2, kind: "cancelled" })]));
    vi.stubGlobal("fetch", fetch);
    render(<RestartHistory id="task-1" />);
    await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(2));
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(String((fetch.mock.calls[1] as unknown[])[0])).toContain("offset=1");
  });

  it("draws nothing for a task with no lines, an unknown kind, a 404 or a failed read", async () => {
    const cases: Response[] = [
      page([]),
      page([line({ id: 1, kind: "mystery" as CrewTaskLedgerLine["kind"] })]),
      new Response(JSON.stringify({ code: "not_found", message: "No such route." }), { status: 404 }),
      new Response(JSON.stringify({ code: "internal", message: "Broke." }), { status: 500 }),
    ];
    for (const answer of cases) {
      const fetch = vi.fn(async () => answer.clone());
      vi.stubGlobal("fetch", fetch);
      const { container, unmount } = render(<RestartHistory id="task-1" />);
      await waitFor(() => expect(fetch).toHaveBeenCalled());
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(container).toBeEmptyDOMElement();
      expect(screen.queryByRole("alert")).toBeNull();
      unmount();
    }
  });
});
