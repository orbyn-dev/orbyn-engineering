import { GitBranch, PanelRight } from "lucide-react";
import type { Project, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { maskSensitiveDisplayText, useScreenSharePrivacy } from "../../../lib/privacy/screenSharePrivacy";
import { useLayoutWidth } from "../../../lib/useLayout";
import { ACCESS } from "../../../product/composer/access";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { IconButton } from "../../../ui/controls";
import { IssueChip } from "../../issues";
import { ReposChip } from "../../repos";
import { useThreadBranch } from "../../workspace";
import { useThreadChip } from "../ThreadStates";
import { ConnectionStatus } from "../banners/ConnectionStatus";
import { ThreadEngineMarks } from "../banners/ThreadEngineMarks";
import { BranchShortcut, GitActions } from "../header/GitControl";
import { PullChip } from "../header/PullChip";
import { RedactionOffChip } from "../header/RedactionOffChip";
import { ThreadHeaderMenu, type ThreadChiefCommsMenuState } from "../header/ThreadHeaderMenu";
import { SessionFollowTitle, useSessionHeader } from "../session/SessionFollow";

export function TopBar({
  thread,
  project,
  detailsShown: _detailsShown,
  panelShown,
  ideIntegrated,
  onToggleDetails,
  onTogglePanel,
  onToggleTerminal,
  bots,
  chiefComms,
}: {
  thread: Thread;
  project: Project | null;
  detailsShown: boolean;
  panelShown: boolean;
  ideIntegrated?: boolean;
  onToggleDetails(): void;
  onTogglePanel(): void;
  onToggleTerminal?: () => void;
  bots?: readonly DelegatedBotSummary[];
  chiefComms?: ThreadChiefCommsMenuState;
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
  const narrow = layout === "phone";
  const { enabled: privacyMode } = useScreenSharePrivacy();
  const { connection, follow } = useSessionHeader(thread, project);
  const chip = useThreadChip(thread);
  const accessMode = thread.lifecycle?.permission_mode ?? null;
  const accessInfo = accessMode ? ACCESS[accessMode] : null;
  const AccessIcon = accessInfo?.icon ?? null;

  return (
    <header className="topbar" data-topbar-budget="4">
      <div className="crumbs" data-topbar-slot="title">
        {project && !narrow ? (
          <>
            <span className="topbar-project" title={maskSensitiveDisplayText(project.path, privacyMode)}>{project.name}</span>
            <span className="crumb-slash" aria-hidden>/</span>
          </>
        ) : null}
        <SessionFollowTitle thread={thread} bots={bots} summary={follow} narrow={narrow} />
        <span className="page-sub">
          <RedactionOffChip projectId={thread.project_id} />
          <ThreadEngineMarks thread={thread} />
          {connection ? <ConnectionStatus /> : chip}
          {privacyMode ? (
            <span className="topbar-privacy-badge" data-privacy-active="true">
              Privacy on
            </span>
          ) : null}
        </span>
        <ReposChip thread={thread} />
        <IssueChip thread={thread} />
        {!narrow ? <PullChip thread={thread} /> : null}
      </div>
      {!narrow ? (
        <div className="topbar-branch-group" data-topbar-slot="branch-diff">
          {branch ? (
            <span className="page-sub-item topbar-branch" title={branch}>
              <GitBranch size={13} aria-hidden />
              <span className="topbar-branch-name">{branch}</span>
            </span>
          ) : null}
          <GitActions thread={thread} />
        </div>
      ) : null}
      {branch ? <BranchShortcut thread={thread} /> : null}
      {!narrow && accessInfo && AccessIcon ? (
        <span
          className="topbar-access-pill"
          data-topbar-slot="access"
          title={accessInfo.description}
        >
          <AccessIcon size={12} aria-hidden />
          <span>{accessInfo.label}</span>
        </span>
      ) : null}
      <div className="layout-toggles" role="group" aria-label="Layout" data-topbar-slot="inspector">
        {/* A plain button on the phone: the sheet replaces the whole thread, header included, so it is never shown pressed. */}
        {inIde ? null : (
          <IconButton label="Show side panel" data-panel-toggle pressed={narrow ? undefined : panelShown} onClick={onTogglePanel}>
            <PanelRight size={16} aria-hidden />
          </IconButton>
        )}
        <ThreadHeaderMenu
          sessionHint={layout === "phone" || layout === "small" ? follow : null}
          phoneActions={narrow ? { branch } : undefined}
          bots={bots}
          thread={thread}
          chiefComms={chiefComms}
          onToggleDetails={onToggleDetails}
          onToggleTerminal={onToggleTerminal ?? (() => togglePanel("terminal"))}
          onOpenMemory={() => navigate({ name: "memory" })}
        />
      </div>
    </header>
  );
}
