import { useRef } from "react";
import { PanelRight, Sparkles, X } from "lucide-react";
import type { Project, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { maskSensitiveDisplayText, useScreenSharePrivacy } from "../../../lib/privacy/screenSharePrivacy";
import { useLayoutWidth } from "../../../lib/useLayout";
import { useDockedThreadHeader } from "../../../product/shell/dockedThreadHeader";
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
import { useTopBarOverflow } from "./topbar/threadTopBarOverflow";

export function TopBar({
  thread,
  project,
  panelShown,
  focused = false,
  ideIntegrated,
  onToggleDetails,
  onTogglePanel,
  onToggleTerminal,
  bots,
  chiefComms,
}: {
  thread: Thread;
  project: Project | null;
  panelShown: boolean;
  focused?: boolean;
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
  const dockedHeader = useDockedThreadHeader();
  const isDockedIde = Boolean(dockedHeader?.active);
  const dockedNarrow = Boolean(dockedHeader?.narrow);
  const { enabled: privacyMode } = useScreenSharePrivacy();
  const { connection, follow, progress } = useSessionHeader(thread, project);
  const chip = useThreadChip(thread);
  const headerRef = useRef<HTMLElement>(null);
  const crumbsRef = useRef<HTMLDivElement>(null);
  const pageSubRef = useRef<HTMLSpanElement>(null);
  const branchGroupRef = useRef<HTMLDivElement>(null);
  const togglesRef = useRef<HTMLDivElement>(null);
  const overflowEnabled = !focused && !isDockedIde;
  const folded = useTopBarOverflow({
    headerRef,
    crumbsRef,
    pageSubRef,
    branchGroupRef,
    togglesRef,
    enabled: overflowEnabled,
    narrow,
    resetKey: `${thread.id}:${narrow ? 1 : 0}:${overflowEnabled ? 1 : 0}`,
    extraKey: `${thread.title}|${project?.name ?? ""}|${branch ?? ""}|${thread.active_run ? 1 : 0}|${follow ?? ""}|${progress ? `${progress.done}/${progress.total}` : ""}|${privacyMode ? 1 : 0}|${connection ?? ""}|${panelShown ? 1 : 0}`,
  });
  const hasOverflow = folded.issues || folded.repos || folded.prs || folded.git;
  const overflowActions =
    overflowEnabled && hasOverflow
      ? { branch, git: folded.git, prs: folded.prs, issues: folded.issues, repos: folded.repos }
      : undefined;

  return (
    <header
      ref={headerRef}
      className="topbar"
      data-topbar-budget={focused ? "2" : isDockedIde ? "2" : "3"}
      data-docked-ide={isDockedIde ? "true" : undefined}
    >
      <div ref={crumbsRef} className="crumbs" data-topbar-slot="title">
        {project && !narrow && !focused && !isDockedIde ? (
          <>
            <span className="topbar-project" title={maskSensitiveDisplayText(project.path, privacyMode)}>{project.name}</span>
            <span className="crumb-slash" aria-hidden>/</span>
          </>
        ) : null}
        <SessionFollowTitle thread={thread} bots={bots} summary={follow} progress={progress} narrow={narrow || isDockedIde} />
        <span ref={pageSubRef} className="page-sub">
          {!focused && !isDockedIde ? <RedactionOffChip projectId={thread.project_id} /> : null}
          {!focused && !isDockedIde ? <ThreadEngineMarks thread={thread} /> : null}
          {connection ? <ConnectionStatus /> : focused || isDockedIde ? null : chip}
          {privacyMode ? (
            <span className="topbar-privacy-badge" data-privacy-active="true">
              Privacy on
            </span>
          ) : null}
        </span>
        {!focused && !isDockedIde && !folded.repos ? <ReposChip thread={thread} /> : null}
        {!focused && !isDockedIde && !folded.issues ? <IssueChip thread={thread} /> : null}
        {!narrow && !focused && !isDockedIde && !folded.prs ? <PullChip thread={thread} /> : null}
      </div>
      {!narrow && !focused && !isDockedIde ? (
        <div ref={branchGroupRef} className="topbar-branch-group" data-topbar-slot="branch-diff">
          {!folded.git ? <GitActions thread={thread} branch={branch} /> : null}
        </div>
      ) : null}
      {(branch || folded.git) && !isDockedIde ? <BranchShortcut thread={thread} /> : null}
      <div ref={togglesRef} className="layout-toggles" role="group" aria-label="Layout" data-topbar-slot="inspector">
        {isDockedIde && (!dockedNarrow || dockedHeader?.hasActiveFile) ? (
          <IconButton
            label="Fix with Orbyn"
            title={dockedHeader?.fixTitle}
            disabled={!dockedHeader?.canFix}
            onClick={() => dockedHeader?.onFix()}
          >
            <Sparkles size={14} aria-hidden />
          </IconButton>
        ) : null}
        {/* A plain button on the phone: the sheet replaces the whole thread, header included, so it is never shown pressed. */}
        {inIde || isDockedIde ? null : (
          <IconButton label="Show side panel" data-panel-toggle pressed={narrow ? undefined : panelShown} onClick={onTogglePanel}>
            <PanelRight size={16} aria-hidden />
          </IconButton>
        )}
        <ThreadHeaderMenu
          sessionHint={layout === "phone" || layout === "small" ? follow : null}
          phoneActions={narrow && !isDockedIde ? { branch } : undefined}
          overflowActions={overflowActions}
          bots={bots}
          thread={thread}
          chiefComms={chiefComms}
          onToggleDetails={onToggleDetails}
          onToggleTerminal={onToggleTerminal ?? (() => togglePanel("terminal"))}
          onOpenMemory={() => navigate({ name: "memory" })}
        />
        {isDockedIde && !dockedNarrow ? (
          <IconButton
            label="Hide Chat pane"
            title="Hide Chat pane"
            onClick={() => dockedHeader?.onClose()}
          >
            <X size={14} aria-hidden />
          </IconButton>
        ) : null}
      </div>
    </header>
  );
}
