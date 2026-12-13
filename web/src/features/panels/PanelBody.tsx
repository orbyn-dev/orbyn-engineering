import { useRef, type ReactNode } from "react";
import type { Thread } from "../../api/types";
import { isFileTab, parseBotTab, type RightTab } from "../../product/state/ui";
import { CrewPanelTab } from "../crew";
import { DevicesPanel } from "../devices";
import { LibraryPanel } from "../library";
import { ProjectMemoryPanel } from "../memory";
import { ToolsTab } from "../tools";
import { ActivityDestination } from "./activity/ActivityPanel";
import { BrowserPanel } from "./browser/BrowserPanel";
import type { DiffBookmark } from "./diff/diffBookmark";
import { DiffPanel } from "./diff/DiffPanel";
import { FileTab } from "./files/FileTab";
import { GatePanel } from "./gate";
import { ReviewPanel } from "./review/ReviewPanel";
import { TerminalDrawerBody } from "./terminal/TerminalDrawerBody";
import { insertIntoTerminal } from "./terminal/terminalControls";

/** What the open tab shows. Thread-owned tabs (`side`, `linked`, `details`, `memory`) can arrive via `content`. */
export function PanelBody({
  tab,
  thread,
  content,
  renderBotTab,
  repoName,
  onCloseTab,
}: {
  tab: RightTab;
  thread: Thread;
  content: { side?: ReactNode; linked?: ReactNode; details?: ReactNode; memory?: ReactNode };
  renderBotTab?: (botId: string) => ReactNode;
  /** The repository's name for a tab of another repository's file. */
  repoName?: string;
  onCloseTab?(tab: RightTab): void;
}) {
  const preview = useRef<{ threadId: string; id: string } | null>(null);
  const terminal = useRef<{ threadId: string; group: string } | null>(null);
  const bookmark = useRef<DiffBookmark | null>(null);
  const botId = parseBotTab(tab);
  if (botId !== null) return renderBotTab?.(botId) ?? null;
  if (tab === "browser") return <BrowserPanel key={thread.id} threadId={thread.id} selection={preview} />;
  if (tab === "diff") return <DiffPanel key={thread.id} threadId={thread.id} bookmark={bookmark} />;
  if (isFileTab(tab)) return <FileTab key={tab} id={tab} threadId={thread.id} {...(repoName === undefined ? {} : { repoName })} />;
  if (tab === "memory") return content.memory ?? <ProjectMemoryPanel projectId={thread.project_id} />;
  if (tab === "details") return content.details ?? null;
  if (tab === "terminal") return <TerminalDrawerBody key={thread.id} threadId={thread.id} embedded selection={terminal} onClose={() => onCloseTab?.("terminal")} />;
  if (tab === "activity") return <ActivityDestination key={thread.id} threadId={thread.id} />;
  if (tab === "tools") return <ToolsTab key={thread.id} threadId={thread.id} engine={thread.engine} />;
  if (tab === "devices") return <DevicesPanel key={thread.id} threadId={thread.id} />;
  if (tab === "crew") return <CrewPanelTab key={thread.id} />;
  if (tab === "library") return <LibraryPanel key={thread.id} threadId={thread.id} typeIntoTerminal={insertIntoTerminal} />;
  if (tab === "review") return <ReviewPanel key={thread.id} threadId={thread.id} />;
  if (tab === "gate") return <GatePanel key={thread.id} threadId={thread.id} />;
  return content[tab as "side" | "linked"];
}
