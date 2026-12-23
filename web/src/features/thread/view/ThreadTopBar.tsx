import { Eye, EyeOff, GitBranch, PanelRight } from "lucide-react";
import type { Project, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { maskSensitiveDisplayText, SCREEN_SHARE_PRIVACY_SHORTCUT, useScreenSharePrivacy } from "../../../lib/privacy/screenSharePrivacy";
import { useLayoutWidth } from "../../../lib/useLayout";
import { formatShortcut } from "../../../product/shell/shortcuts";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { NarrowBack } from "../../../product/ui/states";
import { IconButton } from "../../../ui/controls";
import { FamilyChip, FamilyLine } from "../../family";
import { IssueChip } from "../../issues";
import { ReposChip } from "../../repos";
import { useThreadBranch } from "../../workspace";
import { useThreadChip } from "../ThreadStates";
import { ConnectionStatus } from "../banners/ConnectionStatus";
import { ThreadEngineMarks } from "../banners/ThreadEngineMarks";
import { BranchShortcut, GitActions } from "../header/GitControl";
import { PullChip } from "../header/PullChip";
import { RedactionOffChip } from "../header/RedactionOffChip";
import { ThreadHeaderMenu } from "../header/ThreadHeaderMenu";
import { TopBarAccessPill } from "../header/studio/TopBarAccessPill";
import { TopBarDiffSwitch } from "../header/studio/TopBarDiffSwitch";
import "../header/studio/studioTopBar.css";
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
  const { enabled: privacyMode, toggle: togglePrivacyMode } = useScreenSharePrivacy();
  const privacyShortcut = formatShortcut(SCREEN_SHARE_PRIVACY_SHORTCUT);
  const { connection, follow } = useSessionHeader(thread, project);
  const chip = useThreadChip(thread);

  return (
    <header className="topbar" data-studio-topbar="2-zone">
      {narrow ? <NarrowBack /> : null}
      <div className="crumbs">
        {project && !narrow ? (
          <>
            <span className="topbar-project" title={maskSensitiveDisplayText(project.path, privacyMode)}>{project.name}</span>
            <span className="crumb-slash" aria-hidden>/</span>
          </>
        ) : null}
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
          <FamilyLine thread={thread} />
          {connection ? (
            <ConnectionStatus />
          ) : (
            chip
          )}
        </span>
        <ReposChip thread={thread} />
        <IssueChip thread={thread} />
        <PullChip thread={thread} />
        <FamilyChip thread={thread} bots={bots} />
      </div>
      <GitActions thread={thread} />
      {branch ? <BranchShortcut thread={thread} /> : null}
      {!narrow && !inIde ? <TopBarDiffSwitch threadId={thread.id} trusted={project?.trusted ?? true} /> : null}
      {!narrow ? <TopBarAccessPill thread={thread} onToggleDetails={onToggleDetails} /> : null}
      {!narrow || privacyMode ? (
        <button
          type="button"
          className="topbar-privacy-toggle"
          data-privacy-toggle
          data-active={privacyMode ? "true" : undefined}
          aria-pressed={privacyMode}
          aria-label="Screen-sharing privacy mode"
          title={`Screen-sharing privacy mode (${privacyShortcut})`}
          onClick={() => togglePrivacyMode()}
        >
          {privacyMode ? <EyeOff size={14} aria-hidden /> : <Eye size={15} aria-hidden />}
          {privacyMode ? <span className="topbar-privacy-badge">Privacy on</span> : null}
        </button>
      ) : null}
      <div className="layout-toggles" role="group" aria-label="Layout">
        {/* A plain button on the phone: the sheet replaces the whole thread, header included, so it is never shown pressed. */}
        {inIde ? null : (
          <IconButton label="Show side panel" data-panel-toggle pressed={narrow ? undefined : panelShown} onClick={onTogglePanel}>
            <PanelRight size={16} aria-hidden />
          </IconButton>
        )}
        <ThreadHeaderMenu
          sessionHint={layout === "phone" || layout === "small" ? follow : null}
          bots={bots}
          thread={thread}
          onToggleDetails={onToggleDetails}
          onToggleTerminal={onToggleTerminal ?? (() => togglePanel("terminal"))}
          onOpenMemory={() => navigate({ name: "memory" })}
        />
      </div>
    </header>
  );
}
