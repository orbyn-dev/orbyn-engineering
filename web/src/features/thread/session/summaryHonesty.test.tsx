import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { logs as mockLogs } from "../../../../mock/fixtures/logs";
import { threads as mockThreads } from "../../../../mock/fixtures/threads";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { summarizeWork } from "../../../product/timeline/toolTrace";
import type { ToolItem } from "../../../product/timeline/types";
import { installMockFetch } from "../../../test-support";
import { BranchRow } from "../header/GitControl";
import { callRuns, turnOutcomeText } from "../tools/toolCalls";

describe("PR 3A UX-031 thread data and tool-call summary honesty", () => {
  it("reconciles collapsed work summary with expanded command count and total tool calls on t-tools", () => {
    const events = mockLogs()["t-tools"]!;
    const projected = applyEvents("t-tools", emptyLog, events);
    const tools = projected.items.filter((item): item is ToolItem => item.kind === "tool");

    const collapsed = summarizeWork(tools);
    const footer = turnOutcomeText(tools, false, false);
    const commandTotal = callRuns(tools)
      .filter((run) => run.kind === "command")
      .reduce((sum, run) => sum + run.items.length, 0);

    expect(tools).toHaveLength(13);
    expect(commandTotal).toBe(5);
    expect(footer).toBe("13 tool calls · 12 succeeded · 1 failed");
    expect(collapsed.summary).toBe("Ran 5 commands (1 failed), changed 2 files, and performed 6 other actions");
    expect(collapsed.failed).toBe(true);
  });

  it("reconciles collapsed work summary on t-summary-work with failed command and unanswered fetch", () => {
    const events = mockLogs()["t-summary-work"]!;
    const projected = applyEvents("t-summary-work", emptyLog, events);
    const tools = projected.items.filter((item): item is ToolItem => item.kind === "tool");

    expect(tools).toHaveLength(15);
    expect(turnOutcomeText(tools, false, false)).toBe(
      "15 tool calls · 13 succeeded · 1 failed · 1 no result reported",
    );
    expect(summarizeWork(tools).summary).toBe(
      "Changed 2 files, ran 5 commands (1 failed), and performed 7 other actions; 1 tool call with no result reported",
    );
  });

  it("does not report an unstarted or approval-denied command (exitCode: null) as having run", () => {
    const makeTool = (over: Partial<ToolItem> & Pick<ToolItem, "key" | "callId" | "name">): ToolItem => ({
      seq: 1,
      ts: "2026-12-24T00:00:00Z",
      runId: "r-1",
      kind: "tool",
      args: "{}",
      output: "",
      result: "ok",
      done: true,
      exitCode: null,
      ...over,
    });
    const tools: ToolItem[] = [
      makeTool({
        key: "t1",
        callId: "c1",
        name: "Read",
        args: '{"file_path":"/repo/a.ts"}',
        outcome: "success",
      }),
      makeTool({
        key: "t2",
        callId: "c2",
        name: "Bash",
        args: '{"command":"rm -rf /tmp/demo"}',
        result: "Command denied by user",
        outcome: "failure",
        exitCode: null,
      }),
    ];
    const summarized = summarizeWork(tools);
    expect(summarized.summary).toBe("Read 1 file; 1 tool call failed");
    expect(summarized.summary).not.toContain("Ran 1 command");
    expect(summarized.failed).toBe(true);
  });

  it("shows the worktree checkout path in BranchRow under Branch: approval-timeout", () => {
    installMockFetch();
    const thread = mockThreads().find((entry) => entry.id === "t-approval")!;
    expect(thread.cwd).toBe("/Users/dev/code/orbyn-engineering-app-wt/approval-timeout");

    // Even if a caller passes a base repo cwd alongside a worktree, BranchRow must display the worktree path.
    render(
      <BranchRow
        thread={{ ...thread, cwd: "/Users/dev/code/orbyn-engineering-app" }}
        branch="approval-timeout"
      />,
    );
    const row = screen.getByRole("button", { name: "Branch approval-timeout" });
    expect(row).toHaveTextContent("/Users/dev/code/orbyn-engineering-app-wt/approval-timeout");
    expect(row).toHaveAttribute(
      "title",
      "approval-timeout · /Users/dev/code/orbyn-engineering-app-wt/approval-timeout",
    );
  });

  it("pins PointAndChatTip dismiss button top-right on narrow screens", () => {
    const css = readFileSync(
      join(process.cwd(), "src/features/onboarding/pointAndChat/pointAndChatTip.css"),
      "utf8",
    );
    expect(css).toMatch(/\.point-chat-tip\s*\{[^}]*position:\s*relative;/s);
    const narrow = /@media \(max-width: 599px\)\s*\{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
    expect(narrow).toMatch(/\.point-chat-tip-dismiss\s*\{[^}]*position:\s*absolute;[^}]*top:\s*6px;[^}]*right:\s*6px;/s);
    expect(narrow).toMatch(/\.point-chat-tip\s*\{[^}]*padding:\s*10px 38px 10px 12px;/s);
  });
});
