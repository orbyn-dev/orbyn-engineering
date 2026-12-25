import { memo, useRef, type ReactNode } from "react";
import type { Thread } from "../../api/types";
import { isFileTab, isSessionTab, parseBotTab, type RightTab } from "../../product/state/ui";
import { CrewPanelTab } from "../crew";
import { DevicesPanel } from "../devices";
import { ToolsTab } from "../tools";
import { ActivityDestination, type ActivitySections } from "./activity/ActivityPanel";
import { BrowserPanel } from "./browser/BrowserPanel";
import type { DiffBookmark } from "./diff/diffBookmark";
import { DiffPanel } from "./diff/DiffPanel";
import { FileTab } from "./files/FileTab";
import { ReviewPanel } from "./review/ReviewPanel";
import { insertIntoTerminal } from "./terminal/terminalControls";
import { TerminalDrawerBody } from "./terminal/TerminalDrawerBody";

/** What the open tab shows. */
export const PanelBody = memo(function PanelBody({
  tab,
  thread,
  renderBotTab,
  renderSideChat,
  renderSessionPanel,
  activitySections,
  repoName,
  onCloseTab,
}: {
  tab: RightTab;
  thread: Thread;
  renderBotTab?: (botId: string) => ReactNode;
  /** The thread-scoped session panel (ThreadView owns it so panels need not import thread). */
  renderSideChat?: () => ReactNode;
  renderSessionPanel?: () => ReactNode;
  activitySections?: ActivitySections;
  /** The repository's name for a tab of another repository's file. */
  repoName?: string;
  onCloseTab?(tab: RightTab): void;
}) {
  const preview = useRef<{ threadId: string; id: string } | null>(null);
  const terminal = useRef<{ threadId: string; group: string } | null>(null);
  const bookmark = useRef<DiffBookmark | null>(null);
  const botId = parseBotTab(tab);
  if (botId !== null) return renderBotTab?.(botId) ?? null;
  if (tab === "side-chat") return renderSideChat?.() ?? null;
  if (isSessionTab(tab)) return renderSessionPanel?.() ?? null;
  if (tab === "browser") return <BrowserPanel key={thread.id} threadId={thread.id} selection={preview} inPanelHost />;
  if (tab === "diff") return <DiffPanel key={thread.id} threadId={thread.id} bookmark={bookmark} />;
  if (isFileTab(tab)) return <FileTab key={tab} id={tab} threadId={thread.id} {...(repoName === undefined ? {} : { repoName })} />;
  if (tab === "terminal") return <TerminalDrawerBody key={thread.id} threadId={thread.id} embedded inPanelHost selection={terminal} onClose={() => onCloseTab?.("terminal")} />;
  if (tab === "activity") return <ActivityDestination key={thread.id} threadId={thread.id} sections={activitySections} />;
  if (tab === "tools") return <ToolsTab key={thread.id} threadId={thread.id} engine={thread.engine} typeIntoTerminal={insertIntoTerminal} />;
  if (tab === "devices") return <DevicesPanel key={thread.id} threadId={thread.id} />;
  if (tab === "crew") return <CrewPanelTab key={thread.id} />;
  if (tab === "review") return <ReviewPanel key={thread.id} threadId={thread.id} />;
  return null;
});
