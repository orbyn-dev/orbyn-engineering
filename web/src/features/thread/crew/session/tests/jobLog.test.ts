import { describe, expect, it } from "vitest";
import { JOB_LOG_BUFFER_LIMIT, jobLogPath, mergeJobLogText, type CrewJobLog } from "../jobLog";

const chunk = (over: Partial<CrewJobLog> = {}): CrewJobLog => ({
  text: "line\n", next_cursor: 5, truncated: false, ended: false, available: true, ...over,
});

describe("mergeJobLogText", () => {
  it("appends a cursor delta and keeps the buffer when nothing new arrived", () => {
    const first = mergeJobLogText("", chunk({ text: "one\n" }));
    expect(first).toEqual({ text: "one\n", trimmed: false });
    expect(mergeJobLogText(first.text, chunk({ text: "two\n" }))).toEqual({ text: "one\ntwo\n", trimmed: false });
    expect(mergeJobLogText("one\n", chunk({ text: "" }))).toEqual({ text: "one\n", trimmed: false });
  });

  it("replaces the buffer when the service reports earlier bytes were skipped or the file reset", () => {
    expect(mergeJobLogText("stale tail\n", chunk({ text: "fresh window\n", truncated: true }))).toEqual({ text: "fresh window\n", trimmed: false });
  });

  it("clears the buffer when the log is unavailable", () => {
    expect(mergeJobLogText("old lines\n", chunk({ text: "", available: false, next_cursor: 0, truncated: false }))).toEqual({ text: "", trimmed: false });
  });

  it("bounds the view to the last 64 KiB and says so when it had to trim", () => {
    const long = "x".repeat(JOB_LOG_BUFFER_LIMIT + 10);
    const merged = mergeJobLogText("", chunk({ text: long }));
    expect(merged.trimmed).toBe(true);
    expect(merged.text).toHaveLength(JOB_LOG_BUFFER_LIMIT);
    expect(merged.text).toBe(long.slice(long.length - JOB_LOG_BUFFER_LIMIT));
    // A delta that fits exactly is not trimmed.
    expect(mergeJobLogText("a".repeat(JOB_LOG_BUFFER_LIMIT - 1), chunk({ text: "b" }))).toEqual({
      text: "a".repeat(JOB_LOG_BUFFER_LIMIT - 1) + "b", trimmed: false,
    });
  });
});

describe("jobLogPath", () => {
  it("omits the cursor on the first poll and encodes the absolute byte cursor afterwards", () => {
    expect(jobLogPath("lead", "j1", null)).toBe("/api/crew/threads/lead/jobs/j1/log");
    expect(jobLogPath("lead", "j1", 0)).toBe("/api/crew/threads/lead/jobs/j1/log?cursor=0");
    expect(jobLogPath("a/b", "job 1", 4194304)).toBe("/api/crew/threads/a%2Fb/jobs/job%201/log?cursor=4194304");
  });
});
