import { render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as sse from "../../api/sse";
import * as streamHub from "../../api/streamHub";
import { emptyLog } from "../timeline/projection";
import { useThreadLogs, useThreadStream } from "./threadLogs";

afterEach(() => {
  vi.restoreAllMocks();
  useThreadLogs.setState(useThreadLogs.getInitialState(), true);
});

function Probe({ threadId, activeRunId }: { threadId: string; activeRunId?: string | null }) {
  useThreadStream(threadId, activeRunId);
  return null;
}

describe("useThreadStream catch-up reconciliation (#3222)", () => {
  it("requests a single catch-up resubscribe when activeRunId becomes null while an open run remains in log.runs", () => {
    vi.spyOn(sse, "followThread").mockImplementation(() => () => undefined);
    const resubscribe = vi.spyOn(streamHub, "resubscribeTopic").mockImplementation(() => undefined);

    useThreadLogs.setState({
      streams: { t1: { status: "live", failure: null } },
      logs: {
        t1: {
          ...emptyLog,
          lastSeq: 3934,
          runs: { r1: { startedAt: "2026-12-11T08:00:00Z", endedAt: null, outcome: null } },
        },
      },
    });

    // While the run is still active on the server, no catch-up resubscribe fires.
    const view = render(<Probe threadId="t1" activeRunId="r1" />);
    expect(resubscribe).not.toHaveBeenCalled();

    // Once active_run becomes null on the server while log.runs.r1.endedAt is still null, trigger catch-up once.
    view.rerender(<Probe threadId="t1" activeRunId={null} />);
    expect(resubscribe).toHaveBeenCalledTimes(1);
    expect(resubscribe).toHaveBeenCalledWith("thread:t1");

    // Re-rendering in the same state does not loop.
    view.rerender(<Probe threadId="t1" activeRunId={null} />);
    expect(resubscribe).toHaveBeenCalledTimes(1);
  });

  it("does not resubscribe when all runs in log.runs already have endedAt", () => {
    vi.spyOn(sse, "followThread").mockImplementation(() => () => undefined);
    const resubscribe = vi.spyOn(streamHub, "resubscribeTopic").mockImplementation(() => undefined);

    useThreadLogs.setState({
      streams: { t1: { status: "live", failure: null } },
      logs: {
        t1: {
          ...emptyLog,
          lastSeq: 3988,
          runs: { r1: { startedAt: "2026-12-11T08:00:00Z", endedAt: "2026-12-11T08:05:27Z", outcome: "success" } },
        },
      },
    });

    render(<Probe threadId="t1" activeRunId={null} />);
    expect(resubscribe).not.toHaveBeenCalled();
  });
});
