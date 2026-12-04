import { Copy, MessageSquare } from "lucide-react";
import { workDuration } from "../../../lib/format";
import { addTerminalChip } from "../terminal/terminalChip";
import { useUi } from "../../../product/state/ui";
import { copyText } from "../../../product/ui/copyText";
import type { ToolItem } from "../../../product/timeline/types";
import { baseName, parsed, traceTool } from "../../../product/timeline/toolTrace";
import { Button } from "../../../ui/controls";

/** What the failed call printed: its result, or the output it streamed when the result is missing or blank. */
export const failedLog = (tool: ToolItem): string => (tool.result?.trim() ? tool.result : tool.output).trimEnd();

/** The subject of a call in the Activity list: the command itself, or the file it touched. */
function subject(tool: ToolItem): string {
  const trace = traceTool(tool);
  if (trace.command) return trace.command;
  const body = parsed(tool.args);
  const path = body.file_path ?? body.path;
  return typeof path === "string" ? baseName(path) : trace.label;
}

/** A failed call: red, with the time it took and its exit code, and its log open beneath it. */
export function FailedCall({ tool, threadId }: { tool: ToolItem; threadId: string }) {
  const log = failedLog(tool);
  const took = tool.endedAt ? workDuration(Date.parse(tool.endedAt) - Date.parse(tool.ts)) : null;
  const status = [took, tool.exitCode === null ? "failed" : `exit ${tool.exitCode}`].filter(Boolean).join(" · ");
  const send = () => {
    const lines = log.split("\n").length;
    const fields = { title: "Terminal output", output: log, lineStart: 1, lineEnd: lines, command: subject(tool), exitCode: tool.exitCode };
    if (addTerminalChip(threadId, fields, "This output is too long for one message. Filter it first.")) {
      useUi.getState().pushToast("Output added to your message");
    }
  };
  return (
    <div className="activity-failed" role="group" aria-label={`Failed: ${subject(tool)}`}>
      <div className="activity-failed-head">
        <span className="activity-failed-name">{subject(tool)}</span>
        <span className="activity-failed-status">{status}</span>
      </div>
      {log ? (
        <>
          <pre className="activity-failed-log">{log}</pre>
          <div className="activity-failed-acts">
            <Button small tone="quiet" onClick={() => void copyText(log, "Log copied")}>
              <Copy size={12} aria-hidden />
              Copy log
            </Button>
            <Button small onClick={send}>
              <MessageSquare size={12} aria-hidden />
              Send to the agent
            </Button>
          </div>
        </>
      ) : null}
    </div>
  );
}
