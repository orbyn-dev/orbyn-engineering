import type { ReactNode } from "react";
import { callDuration } from "../../../../lib/format";
import { findSubagentForCall } from "../../../../product/timeline/subagent";
import { parsed, toolFailed } from "../../../../product/timeline/toolTrace";
import type { ToolItem } from "../../../../product/timeline/types";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { openChatFolder, openChatSource, useChatQuickPeek } from "../../messages/ChatSourceLinks";
import { useThreadOfTimeline } from "../../timeline/timelineThread";
import { callKind, callPath, listEntries, shownPath, type CallState } from "../../tools/toolCalls";
import { Dot, FooterText } from "./BlockParts";
import { commandBlock } from "./CommandBlock";
import { createBlock, editBlock, readBlock } from "./FileBlocks";
import { GenericBlock } from "./GenericBlock";
import { ListBlock } from "./ListBlock";
import { fetchBlock, mcpBlock, subagentBlock } from "./RemoteBlocks";
import { SearchBlock } from "./SearchBlock";
import { CodeDescribeBlock, CodeRunBlock, CodeSearchBlock, codeToolOf } from "../../../codemode";
import { CrewToolBlock, crewStartDiskLow } from "../../../crew";
import { InspectItem } from "./InspectItem";
import type { BlockContext } from "./types";

function stopNote(state: CallState): ReactNode {
  return state === "stopped" ? "Stopped" : null;
}

export function Block({ item, running, state, ms, cwd, live = false, onNavigate }: { item: ToolItem; running: boolean; state: CallState; ms: number | null; cwd: string | null; live?: boolean; onNavigate?: () => void }) {
  const kind = callKind(item);
  const origin = { threadId: useThreadOfTimeline() ?? "", cwd: cwd ?? "" };
  const subagent = useThreadLogs((state) =>
    kind === "subagent" ? findSubagentForCall(state.logs[origin.threadId]?.subagents, item.callId) : undefined,
  );
  const quickPeek = useChatQuickPeek();
  const revealDiff = useUi((s) => s.revealDiff);
  const showInBrowser = useUi((s) => s.showInBrowser);
  const body = parsed(item.args);
  const duration = ms === null ? null : callDuration(ms);
  const exit = item.exitCode;
  const failed = toolFailed(item);
  const out = item.result ?? item.output;
  const path = callPath(item);
  const shown = path ? shownPath(path, cwd) : null;
  const stopped = stopNote(state);
  const timing = (...parts: ReactNode[]) => (
    <FooterText>
      {[...parts, duration].filter(Boolean).map((part, at) => (
        <span key={at}>
          {at > 0 ? <Dot /> : null}
          {part}
        </span>
      ))}
    </FooterText>
  );

  const ctx: BlockContext = {
    item,
    running,
    cwd,
    origin,
    body,
    duration,
    exit,
    failed,
    out,
    path,
    shown,
    stopped,
    subagent,
    revealFile: (targetPath, line, from, repoId, endLine) => {
      onNavigate?.();
      const raw = line !== null && endLine && endLine > line ? `${targetPath}#L${line}-L${endLine}` : targetPath;
      void openChatSource(from.threadId, targetPath, line, raw, repoId, { endLine: endLine ?? null });
    },
    ...(quickPeek
      ? {
          peekFile: (targetPath: string, line: number | null, endLine?: number | null, repoId?: string) => {
            const raw =
              line !== null && endLine && endLine > line
                ? `${targetPath}#L${line}-L${endLine}`
                : line !== null
                  ? `${targetPath}#L${line}`
                  : targetPath;
            quickPeek({ threadId: origin.threadId || null, path: targetPath, line, raw, repoId });
          },
        }
      : {}),
    revealDiff: (...args) => { onNavigate?.(); revealDiff(...args); },
    showInBrowser: (...args) => { onNavigate?.(); showInBrowser(...args); },
    timing,
  };

  // Orbyn's own Code Mode tools have their own blocks; the raw result stays one click away.
  const code = codeToolOf(item.name);
  if (code === "run") return <CodeRunBlock item={item} live={live} inspect={<InspectItem item={item} />} />;
  if (code === "search") return <CodeSearchBlock item={item} ms={ms} inspect={<InspectItem item={item} />} />;
  if (code === "describe") return <CodeDescribeBlock item={item} ms={ms} inspect={<InspectItem item={item} />} />;

  // A crew start refused for low disk draws the disk sentence, from the numbers in its answer.
  const lowDisk = crewStartDiskLow(item);
  if (lowDisk) return <CrewToolBlock refusal={lowDisk} />;

  switch (kind) {
    case "command":
      return commandBlock(ctx);
    case "read":
      return readBlock(ctx);
    case "edit":
      return editBlock(ctx);
    case "create":
      return createBlock(ctx);
    case "search":
      return <SearchBlock item={item} duration={duration} />;
    case "list": {
      const entries = listEntries(out);
      const joinEntry = (base: string, entry: string) => {
        const cleanEntry = entry.replace(/\/+$/, "");
        if (!cleanEntry) return base;
        if (/^(?:[\\/]|[a-z]:)/i.test(cleanEntry)) return cleanEntry;
        const cleanBase = base.replace(/[\\/]+$/, "");
        return cleanBase === "." || !cleanBase ? cleanEntry : `${cleanBase}/${cleanEntry}`;
      };
      return (
        <ListBlock
          item={item}
          entries={entries}
          duration={duration}
          onOpen={path ? () => { onNavigate?.(); void openChatFolder(origin.threadId, path); } : null}
          onOpenEntry={path ? (entry, isDir) => {
            onNavigate?.();
            const full = joinEntry(path, entry);
            if (isDir) void openChatFolder(origin.threadId, full);
            else void openChatSource(origin.threadId, full, null, full);
          } : null}
          shown={shown}
        />
      );
    }
    case "fetch":
      return fetchBlock(ctx);
    case "mcp":
      return mcpBlock(ctx);
    case "subagent":
      return subagentBlock(ctx);
    default:
      return <GenericBlock item={item} running={running} duration={duration} />;
  }
}
