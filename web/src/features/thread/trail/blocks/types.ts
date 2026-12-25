import type { ReactNode } from "react";
import type { SubagentActivity, ToolItem } from "../../../../product/timeline/types";
import type { useUi } from "../../../../product/state/ui";
import type { callPath } from "../../tools/toolCalls";
import type { parsed } from "../../../../product/timeline/toolTrace";

/** What Block works out once and hands to the renderer for the call's kind. */
export interface BlockContext {
  item: ToolItem;
  running: boolean;
  cwd: string | null;
  origin: { threadId: string; cwd: string };
  body: ReturnType<typeof parsed>;
  duration: string | null;
  exit: ToolItem["exitCode"];
  failed: boolean;
  out: string | undefined;
  path: ReturnType<typeof callPath>;
  shown: string | null;
  stopped: ReactNode;
  /** Projected nested subagent activity matching this call, when present. */
  subagent?: SubagentActivity;
  revealFile(path: string, line: number | null, from: { threadId: string; cwd: string }, repoId?: string, endLine?: number | null): void;
  peekFile?(path: string, line: number | null, endLine?: number | null, repoId?: string): void;
  revealDiff: ReturnType<typeof useUi.getState>["revealDiff"];
  showInBrowser: ReturnType<typeof useUi.getState>["showInBrowser"];
  /** The footer line: the parts given, then the duration. */
  timing(...parts: ReactNode[]): ReactNode;
}
