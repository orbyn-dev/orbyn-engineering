import { GitBranch, PanelRight } from "lucide-react";
import type { Project, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { isWide, useLayoutWidth } from "../../../lib/useLayout";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { NarrowBack } from "../../../product/ui/states";
import { IconButton } from "../../../ui/controls";
import { FamilyChip, FamilyLine } from "../../family";
import { IssueChip } from "../../issues";
import { ReposChip } from "../../repos";
import { threadRunState, useThreadBranch } from "../../workspace";
import { useThreadChip } from "../ThreadStates";
import { ConnectionStatus } from "../banners/ConnectionStatus";
import { ImportedThreadPill } from "../banners/ThreadBanners";
import { ThreadEngineMarks } from "../banners/ThreadEngineMarks";
import { ThreadBotStrip } from "../crew/ThreadBotStrip";
import type { ThreadCrewChannel } from "../crew/useThreadCrewChannel";
import { BranchShortcut, GitActions } from "../header/GitControl";
import { PullChip } from "../header/PullChip";
import { RedactionOffChip } from "../header/RedactionOffChip";
import { SessionButton, ThreadHeaderMenu } from "../header/ThreadHeaderMenu";
import { SessionFollowTitle, useSessionHeader } from "../session/SessionFollow";

export function TopBar({
  thread,
  project,
  detailsShown: _detailsShown,
  panelShown,
  ideIntegrated,
  onToggleDetails,
  onTogglePanel,
  bots,
  handoff,
  selectedBotId,
  onSelectBot,
}: {
  thread: Thread;
  project: Project | null;
  detailsShown: boolean;
  panelShown: boolean;
  ideIntegrated?: boolean;
  onToggleDetails(): void;
  onTogglePanel(): void;
  bots?: readonly DelegatedBotSummary[];
  handoff?: ThreadCrewChannel["handoff"];
  selectedBotId?: string | null;
  onSelectBot?: (botId: string | null) => void;
}) {
  const layout = useLayoutWidth();
  const ideIntegratedState = useUi((state) => state.ideIntegrated);
  const inIde = ideIntegrated ?? ideIntegratedState;
  const togglePanel = useUi((state) => state.togglePanel);
  const projectBranch = useWorkspace(
    (state) => state.managed.data?.targets.find((t) => t.project_id === thread.project_id)?.branch ?? null,
  );
  // The checkout's own branch while the explorer follows it; until then the thread's, or its project's as the shell last read it.
  const liveBranch = useThreadBranch(thread);
  const branch = liveBranch ?? thread.worktree?.branch ?? projectBranch;
  const state = threadRunState(thread);
  const narrow = layout === "phone";
  const { connection, follow } = useSessionHeader(thread, project);
  const chip = useThreadChip(thread);

  return (
    <header className="topbar">
      {narrow ? <NarrowBack /> : null}
      <div className="crumbs">
        <SessionFollowTitle thread={thread} bots={bots} summary={follow} narrow={narrow} />
        <span className="page-sub">
          {branch ? (
            <span className="page-sub-item topbar-branch" title={branch}>
              <GitBranch size={13} aria-hidden />
              <span className="topbar-branch-name">{branch}</span>
            </span>
          ) : null}
          <RedactionOffChip projectId={thread.project_id} />
          <ThreadEngineMarks thread={thread} />
          {project ? (
            <span className="page-sub-item topbar-project" title={project.path}>
              {project.name}
            </span>
          ) : null}
          <ImportedThreadPill thread={thread} />
          <FamilyLine thread={thread} />
          {connection ? (
            <ConnectionStatus />
          ) : (
            chip ?? (thread.active_run && state ? <span className="page-sub-item">{runStateLabels[state]}</span> : null)
          )}
        </span>
        <ReposChip thread={thread} />
        <IssueChip thread={thread} />
        <PullChip thread={thread} />
        <FamilyChip thread={thread} bots={bots} />
      </div>
      {bots && bots.length > 0 && onSelectBot ? (
        <ThreadBotStrip bots={bots} handoff={handoff} selectedBotId={selectedBotId ?? null} onSelectBot={onSelectBot} />
      ) : null}
      <GitActions thread={thread} />
      {branch ? <BranchShortcut thread={thread} /> : null}
      <SessionButton threadId={thread.id} bots={bots} showButton={isWide(layout)} />
      <div className="layout-toggles" role="group" aria-label="Layout">
        {/* A plain button on the phone: the sheet replaces the whole thread, header included, so it is never shown pressed. */}
        {inIde ? null : (
          <IconButton label="Show side panel" data-panel-toggle pressed={narrow ? undefined : panelShown} onClick={onTogglePanel}>
            <PanelRight size={16} aria-hidden />
          </IconButton>
        )}
        <ThreadHeaderMenu
          sessionHint={narrow ? follow : null}
          bots={bots}
          thread={thread}
          onToggleDetails={onToggleDetails}
          onToggleTerminal={() => togglePanel("terminal")}
          onOpenMemory={() => navigate({ name: "memory" })}
        />
      </div>
    </header>
  );
}
