import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SessionJob } from "../../../../../generated/SessionJob";
import type { BackgroundTaskState } from "../../../../../product/timeline/types";
import { JOB_LOG_BUFFER_LIMIT, JOB_LOG_COPY, type CrewJobLog } from "../jobLog";
import { JobSection } from "../JobSection";
import { buildJobRows } from "../sessionRows";

// Polling uses the component's real timer (jsdom's window.setTimeout is not driven by fake timers).
// A 2 s test cadence leaves every assertion and the Stop click well inside one interval; waits observe
// the real poll through waitFor instead of racing an auto-advancing fake clock under load.
vi.mock("../jobLog", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../jobLog")>();
  return { ...actual, JOB_LOG_POLL_MS: 2_000 };
});

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const secs = (n: number) => n as unknown as bigint;
const job = (over: Partial<SessionJob> = {}): SessionJob => ({
  task_id: "j1", kind: "shell", title: "npm test -- keyboard", state: "running",
  started_at: "2026-12-16T10:00:00Z", elapsed_secs: secs(120), stoppable: true, ...over,
});
const log = (over: Partial<CrewJobLog> = {}): CrewJobLog => ({
  text: "", next_cursor: 0, truncated: false, ended: false, available: true, ...over,
});
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

interface Call { url: string; method: string; person: string | null }
let calls: Call[];
let handler: (url: string, init?: RequestInit) => Promise<Response> | Response;

beforeEach(() => {
  calls = [];
  handler = () => json(log());
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const url = String(input);
    const headers = new Headers(init?.headers as HeadersInit | undefined);
    calls.push({ url, method: init?.method ?? "GET", person: headers.get("x-orbyn-person") });
    return handler(url, init);
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const renderJobs = (threadTasks: Record<string, BackgroundTaskState> = {}, jobs: SessionJob[] = [job()]) =>
  render(<JobSection rows={buildJobRows(jobs, [], [])} threadId="lead" threadTasks={threadTasks} onRefresh={vi.fn()} />);

describe("Background job log tail", () => {
  it("tails with the first tail window, then incremental cursor deltas, and stops on ended", async () => {
    handler = (url) => url.endsWith("?cursor=7")
      ? json(log({ text: "line 2\n", next_cursor: 14, ended: true }))
      : json(log({ text: "line 1\n", next_cursor: 7 }));
    // A recorded log path in the session view must never become the read target.
    renderJobs({
      j1: {
        taskId: "j1", kind: "shell", command: "npm test -- keyboard", startedAt: "2026-12-16T10:00:00Z",
        state: "running", stoppable: true, outputTail: "preview", logPath: "/etc/passwd",
      },
    });
    fireEvent.click(screen.getByRole("button", { name: "Log: npm test -- keyboard" }));
    expect(await screen.findByText("Tailing log · live")).toBeInTheDocument();
    const pre = screen.getByLabelText("Log of npm test -- keyboard");
    expect(pre.textContent).toBe("line 1\n");
    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual({ url: "/api/crew/threads/lead/jobs/j1/log", method: "GET", person: null });
    expect(calls[0]!.url).not.toContain("passwd");

    await waitFor(() => expect(calls.length).toBeGreaterThanOrEqual(2), { timeout: 6_000 });
    expect(calls[1]).toEqual({ url: "/api/crew/threads/lead/jobs/j1/log?cursor=7", method: "GET", person: null });
    expect(await screen.findByText(JOB_LOG_COPY.ended)).toBeInTheDocument();
    expect(pre.textContent).toBe("line 1\nline 2\n");
    // Ended stops polling: no further request while the panel stays open.
    await sleep(250);
    expect(calls).toHaveLength(2);
  });

  it("replaces the buffer on a skip/reset and bounds the view to the last 64 KiB", async () => {
    let step = 0;
    handler = () => {
      step += 1;
      if (step === 1) return json(log({ text: "tail window\n", next_cursor: 100, truncated: true }));
      if (step === 2) return json(log({ text: "fresh window\n", next_cursor: 10, truncated: true }));
      return json(log({ text: "z".repeat(JOB_LOG_BUFFER_LIMIT + 5), next_cursor: 20, truncated: true, ended: true }));
    };
    renderJobs();
    fireEvent.click(screen.getByRole("button", { name: "Log: npm test -- keyboard" }));
    expect(await screen.findByText(JOB_LOG_COPY.skipped)).toBeInTheDocument();
    const pre = screen.getByLabelText("Log of npm test -- keyboard");
    expect(pre.textContent).toBe("tail window\n");

    await waitFor(() => expect(pre.textContent).toBe("fresh window\n"), { timeout: 6_000 });
    expect(pre.textContent).not.toContain("tail window");

    await waitFor(() => expect(pre.textContent).toHaveLength(JOB_LOG_BUFFER_LIMIT), { timeout: 6_000 });
    expect(pre.textContent).toBe("z".repeat(JOB_LOG_BUFFER_LIMIT));
    expect(screen.getByText(JOB_LOG_COPY.skipped)).toBeInTheDocument();
    expect(screen.getByText(JOB_LOG_COPY.trimmed)).toBeInTheDocument();
  });

  it("shows the ended-without-output copy honestly", async () => {
    handler = () => json(log({ ended: true }));
    renderJobs();
    fireEvent.click(screen.getByRole("button", { name: "Log: npm test -- keyboard" }));
    expect(await screen.findByText(JOB_LOG_COPY.ended)).toBeInTheDocument();
    expect(screen.getByText(JOB_LOG_COPY.emptyEnded)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: JOB_LOG_COPY.copy })).toBeNull();
    expect(screen.queryByRole("button", { name: JOB_LOG_COPY.stop })).toBeNull();
  });

  it("shows unavailable without polling, and surfaces an error with a retry that recovers", async () => {
    handler = () => json(log({ available: false, text: "", next_cursor: 0 }));
    const unavailable = renderJobs();
    fireEvent.click(screen.getByRole("button", { name: "Log: npm test -- keyboard" }));
    expect(await screen.findByText(JOB_LOG_COPY.unavailable)).toBeInTheDocument();
    expect(screen.queryByLabelText("Log of npm test -- keyboard")).toBeNull();
    expect(screen.queryByRole("button", { name: JOB_LOG_COPY.stop })).toBeNull();
    expect(screen.queryByRole("button", { name: JOB_LOG_COPY.retry })).toBeNull();
    await sleep(250);
    expect(calls).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: JOB_LOG_COPY.close }));
    expect(screen.queryByRole("group", { name: /Job log ·/ })).toBeNull();
    unavailable.unmount();

    calls = [];
    handler = () => json({ code: "log_unreadable", message: "Log reader is unavailable." }, 503);
    renderJobs();
    fireEvent.click(screen.getByRole("button", { name: "Log: npm test -- keyboard" }));
    expect(await screen.findByText("Couldn't read this job's log · Log reader is unavailable.")).toBeInTheDocument();
    await sleep(250);
    expect(calls).toHaveLength(1);
    handler = () => json(log({ text: "recovered\n", next_cursor: 10 }));
    fireEvent.click(screen.getByRole("button", { name: JOB_LOG_COPY.retry }));
    expect(await screen.findByText(JOB_LOG_COPY.tailing)).toBeInTheDocument();
    expect(screen.getByLabelText("Log of npm test -- keyboard").textContent).toBe("recovered\n");
  });

  it("pauses while hidden, stops and resumes tailing from the cursor, and copies the view", async () => {
    let hidden = false;
    const visibility = vi.spyOn(document, "visibilityState", "get").mockImplementation(() => (hidden ? "hidden" : "visible"));
    const writeText = vi.fn().mockResolvedValue(undefined);
    const originalClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    let step = 0;
    handler = () => {
      step += 1;
      if (step === 1) return json(log({ text: "one\n", next_cursor: 4 }));
      if (step === 2) return json(log({ text: "two\n", next_cursor: 8 }));
      return json(log({ text: "three\n", next_cursor: 14, ended: true }));
    };
    try {
      renderJobs();
      // Opening while the tab is hidden fetches nothing until the tab is visible.
      hidden = true;
      fireEvent.click(screen.getByRole("button", { name: "Log: npm test -- keyboard" }));
      await sleep(250);
      expect(calls).toHaveLength(0);

      hidden = false;
      fireEvent(document, new Event("visibilitychange"));
      expect(await screen.findByText(JOB_LOG_COPY.tailing)).toBeInTheDocument();
      expect(calls).toHaveLength(1);

      // Hiding again pauses the next poll; showing resumes it.
      hidden = true;
      fireEvent(document, new Event("visibilitychange"));
      await sleep(250);
      expect(calls).toHaveLength(1);
      hidden = false;
      fireEvent(document, new Event("visibilitychange"));
      await waitFor(() => expect(calls.length).toBeGreaterThanOrEqual(2), { timeout: 6_000 });
      expect(calls[1]!.url).toBe("/api/crew/threads/lead/jobs/j1/log?cursor=4");
      const pre = screen.getByLabelText("Log of npm test -- keyboard");
      await waitFor(() => expect(pre.textContent).toBe("one\ntwo\n"));

      // Stop tailing keeps the view and the cursor; Resume continues from the same cursor, keeping focus off document.body.
      const stopBtn = screen.getByRole("button", { name: JOB_LOG_COPY.stop });
      stopBtn.focus();
      fireEvent.click(stopBtn);
      expect(screen.getByText(JOB_LOG_COPY.stopped)).toBeInTheDocument();
      const resumeBtn = screen.getByRole("button", { name: JOB_LOG_COPY.resume });
      expect(resumeBtn).toHaveFocus();
      await sleep(250);
      expect(calls).toHaveLength(2);
      fireEvent.click(resumeBtn);
      await waitFor(() => expect(calls.length).toBeGreaterThanOrEqual(3), { timeout: 6_000 });
      expect(calls[2]!.url).toBe("/api/crew/threads/lead/jobs/j1/log?cursor=8");
      expect(await screen.findByText(JOB_LOG_COPY.ended)).toBeInTheDocument();
      await waitFor(() => expect(pre.textContent).toBe("one\ntwo\nthree\n"));

      fireEvent.click(screen.getByRole("button", { name: JOB_LOG_COPY.copy }));
      await waitFor(() => expect(writeText).toHaveBeenCalledWith("one\ntwo\nthree\n"));
      expect(await screen.findByRole("button", { name: JOB_LOG_COPY.copied })).toBeInTheDocument();
      const closeBtn = screen.getByRole("button", { name: JOB_LOG_COPY.close });
      closeBtn.focus();
      fireEvent.click(closeBtn);
      expect(screen.getByRole("button", { name: `${JOB_LOG_COPY.affordance}: npm test -- keyboard` })).toHaveFocus();
    } finally {
      visibility.mockRestore();
      if (originalClipboard) Object.defineProperty(navigator, "clipboard", originalClipboard);
      else delete (navigator as unknown as { clipboard?: unknown }).clipboard;
    }
  });
});
