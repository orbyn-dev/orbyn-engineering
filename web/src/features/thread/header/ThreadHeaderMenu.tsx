import { AppWindow, Archive, ArchiveRestore, Brain, CircleCheck, CircleDot, Clock, CloudUpload, Copy, Download, Ellipsis, EyeOff, FileText, FolderGit2, GitBranch, GitCommitHorizontal, GitPullRequest, Info, ListChecks, MessageSquareOff, Network, Pencil, Shield, SquareTerminal, Trash2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { setThreadChiefCommsMode, useCrewFlag, useCrewProfiles } from "../../crew";
import { FamilyPanel } from "../../family";
import { IssueList, useCachedThreadIssues } from "../../issues";
import { GitActionDialog, PublishDialog } from "../../panels";
import { ToolbarPopover, useThreadPullEntry, useThreadPulls } from "../../pulls";
import { RepoList, plain as plainBranch, repoLabel, reposApi, usePickedRepo, useThreadRepos } from "../../repos";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";
import { api } from "../api";
import { SCREEN_SHARE_PRIVACY_SHORTCUT, useScreenSharePrivacy } from "../../../lib/privacy/screenSharePrivacy";
import { useAsync } from "../../../lib/useAsync";
import { useLayoutWidth } from "../../../lib/useLayout";
import { PLANS, type Plan } from "../../../product/git/plans";
import { resolvePublishState, targetsProjectRoot, type PublishSource } from "../../../product/git/publishEligibility";
import { chipLabel } from "../../../product/pulls/labels";
import { useAppMenu, useFocusCapture, useHoldAppMenu } from "../../../product/shell/appMenu";
import { formatShortcut, runHandlers } from "../../../product/shell/shortcuts";
import type { ChiefCommsDowngradeReason } from "../../../generated/ChiefCommsDowngradeReason";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import type { Thread } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { engineById, useWorkspace } from "../../../product/state/workspace";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { IconButton } from "../../../ui/controls";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { archiveThreads, deleteThreadNow, settleThreads, unarchiveThread, unsettleThreads, wakeThreads } from "../../workspace";
import { copyText } from "../../../product/ui/copyText";
import { RenameThreadDialog, snoozeChildren } from "../../workspace";
import { startTranscriptExport } from "../transcriptFile/exportAction";
import { getRememberedThreadMode, subscribeThreadMode } from "../crew/useComposerCrew";
import { PullList } from "./PullChip";

/** Every thread below this one (side chats, children) and the thread itself. */
export function familyOf(thread: Thread, threads: Readonly<Record<string, Thread>>): Thread[] {
  const family = [thread];
  for (let at = 0; at < family.length; at++) {
    const parent = family[at]!;
    for (const other of Object.values(threads)) {
      if (other.lifecycle?.parent_thread_id === parent.id && !family.includes(other)) family.push(other);
    }
  }
  return family;
}

const MENU_WIDTH = 220;

export interface ThreadChiefCommsMenuState {
  mode?: ChiefCommsMode | null;
  effectiveMode?: ChiefCommsMode | null;
  downgradeReason?: ChiefCommsDowngradeReason | null;
  onSnapshot?: (snapshot: ThreadBotsResponse) => void;
  onRefresh?: () => void;
}

export interface ThreadPhoneMenuActions {
  branch: string | null;
  onOpenBranch?: () => void;
}

export interface ThreadOverflowMenuActions {
  branch: string | null;
  git: boolean;
  prs: boolean;
  issues: boolean;
  repos: boolean;
}

/** The thread's own menu at the right of its header: Session, Details, Terminal, Memory (when provided), phone/overflow header actions (when provided), then Settle and Snooze, Rename, Copy folder path, Export transcript, Archive (or Unarchive), the App menu on Windows, and Delete thread. */
export function ThreadHeaderMenu({
  thread,
  bots,
  sessionHint,
  phoneActions,
  overflowActions,
  chiefComms,
  onToggleDetails,
  onToggleTerminal,
  onOpenMemory,
}: {
  thread: Thread;
  bots?: readonly DelegatedBotSummary[];
  sessionHint?: string | null;
  phoneActions?: ThreadPhoneMenuActions;
  overflowActions?: ThreadOverflowMenuActions;
  chiefComms?: ThreadChiefCommsMenuState;
  onToggleDetails?(): void;
  onToggleTerminal?(): void;
  onOpenMemory?(): void;
}) {
  const [menu, setMenu] = useState<{ x: number; y: number; appItems: MenuItem[] | null } | null>(null);
  const appMenu = useAppMenu((state) => state.host);
  const appCapture = useFocusCapture((from) => appMenu?.capture(from) ?? null);
  useHoldAppMenu();
  const [session, setSession] = useState(false);
  const [linkedOpen, setLinkedOpen] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [gitPlan, setGitPlan] = useState<Plan | null>(null);
  const [publishing, setPublishing] = useState<PublishSource | null>(null);
  const [popover, setPopover] = useState<{ kind: "pulls" | "issues" | "repos"; sheet: boolean } | null>(null);
  const [commsSaving, setCommsSaving] = useState(false);
  const [localComms, setLocalComms] = useState<ThreadBotsResponse | null>(null);
  const [, setModeVersion] = useState(0);
  const crewPreview = useCrewFlag();
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => state.projects[thread.project_id]);
  const { enabled: privacyMode, toggle: togglePrivacyMode } = useScreenSharePrivacy();
  const privacyShortcut = formatShortcut(SCREEN_SHARE_PRIVACY_SHORTCUT);
  const sessionLabel = crewPreview ? "Session plan" : "Session";
  const threads = useWorkspace((state) => state.threads);
  const project = useWorkspace((state) => state.projects.data?.find((entry) => entry.id === thread.project_id) ?? null);
  const managedBranch = useWorkspace(
    (state) => state.managed.data?.targets.find((entry) => entry.project_id === thread.project_id)?.branch ?? null,
  );
  const engine = useWorkspace((state) => engineById(state.engines.data, thread.engine));
  const button = useRef<HTMLDivElement>(null);
  const threadIdRef = useRef(thread.id);
  threadIdRef.current = thread.id;
  const saveSeqRef = useRef(0);
  const isPhone = useLayoutWidth() === "phone";
  const phoneEnabled = Boolean(phoneActions);
  const overflowGit = phoneEnabled || Boolean(overflowActions?.git);
  const overflowPulls = phoneEnabled || Boolean(overflowActions?.prs);
  const overflowIssues = Boolean(overflowActions?.issues);
  const overflowRepos = Boolean(overflowActions?.repos);
  const pullsSyncActive = overflowPulls && (menu !== null || popover?.kind === "pulls");
  const pullsRetain = pullsSyncActive || Boolean(overflowActions?.prs);
  const menuGitActive = menu !== null && overflowGit && !thread.active_run;
  const { repos, settled: reposSettled, failed: reposFailed, reload: reloadRepos } = useThreadRepos(
    thread.id,
    0,
    overflowRepos || popover?.kind === "repos" || gitPlan !== null || publishing !== null || ((overflowGit || overflowPulls) && (menu !== null || popover?.kind === "pulls")),
  );
  const choice = usePickedRepo(thread.id, repos, reloadRepos, reposSettled, reposFailed);
  const branchKey = menuGitActive
    ? `git-branches:${thread.id}${choice.repoId === undefined ? "" : `:${choice.repoId}`}`
    : "git-branches:closed";
  const branches = useAsync(
    branchKey,
    (signal) => api.branches(thread.id, signal, ...(choice.repoId === undefined ? [] : [choice.repoId])),
    { enabled: menuGitActive, fresh: true },
  );
  const targetsProject = targetsProjectRoot(choice, thread.project_id);
  const projectRepoEnabled = menuGitActive && targetsProject && !thread.scratch && !thread.project_removed;
  const projectReposKey = projectRepoEnabled ? `git-project-repos:${thread.project_id}` : "git-project-repos:closed";
  const projectRepos = useAsync(
    projectReposKey,
    (signal) => reposApi().list(thread.project_id, signal).catch(() => null),
    { enabled: projectRepoEnabled, fresh: true },
  );
  const { items: cachedIssues } = useCachedThreadIssues(thread.id);
  const pullEntry = useThreadPullEntry(thread.id);
  const loadPulls = useThreadPulls((state) => state.load);
  const retainPulls = useThreadPulls((state) => state.retain);
  const syncPullRepos = useThreadPulls((state) => state.syncRepos);
  useEffect(() => {
    if (!pullsRetain) return undefined;
    return retainPulls(thread.id);
  }, [pullsRetain, retainPulls, thread.id]);
  useEffect(() => {
    if (!pullsSyncActive) return;
    void loadPulls({ id: thread.id, project_id: thread.project_id }, true);
  }, [pullsSyncActive, loadPulls, thread.id, thread.project_id]);
  useEffect(() => {
    if (pullsSyncActive && reposSettled) {
      void syncPullRepos({ id: thread.id, project_id: thread.project_id }, repos);
    }
  }, [pullsSyncActive, reposSettled, repos, syncPullRepos, thread.id, thread.project_id]);

  useEffect(() => subscribeThreadMode(() => setModeVersion((v) => v + 1)), []);

  useEffect(() => {
    saveSeqRef.current += 1;
    setLocalComms(null);
    setCommsSaving(false);
  }, [thread.id]);

  useEffect(() => {
    setLocalComms(null);
  }, [chiefComms?.mode, chiefComms?.effectiveMode, chiefComms?.downgradeReason, thread.engine]);

  // Only fetch snooze presets and construct menu items when the menu is open, so thread switches stay lightweight.
  const settings = useAsync("server-settings", (signal) => api.settings(signal), {
    keep: true,
    enabled: menu !== null,
  });
  const presets = settings.data?.snooze_presets ?? [];
  const busy = familyOf(thread, threads).some((member) => member.active_run !== null);
  const relation = thread.lifecycle?.relation ?? null;
  const engineLacksMcp = engine !== null && engine.capabilities.mcp === false;
  const scopedLocalComms = !chiefComms?.onSnapshot && localComms?.thread_id === thread.id ? localComms : null;
  const savedCommsMode = scopedLocalComms?.chief_comms_mode ?? chiefComms?.mode;
  const downgradeReason =
    scopedLocalComms?.chief_comms_downgrade_reason
    ?? chiefComms?.downgradeReason
    ?? (engineLacksMcp ? "engine_without_mcp" : null);
  const inheritedCommsMode: ChiefCommsMode =
    projectProfile && !projectProfile.useGlobalDefaults && projectProfile.chiefCommsMode
      ? projectProfile.chiefCommsMode
      : globalProfile.chiefCommsMode;
  const effectiveCommsMode: ChiefCommsMode =
    scopedLocalComms?.effective_chief_comms_mode
    ?? chiefComms?.effectiveMode
    ?? (downgradeReason ? "standard" : (savedCommsMode ?? inheritedCommsMode));
  const effectiveThreadMode =
    getRememberedThreadMode(thread.id)
    ?? projectProfile?.defaultThreadMode
    ?? globalProfile.defaultThreadMode;
  const eligibleChiefThread =
    crewPreview
    && projectProfile?.status === "ready"
    && effectiveThreadMode === "team"
    && relation !== "crew"
    && relation !== "subagent"
    && relation !== "side"
    && relation !== "side_chat"
    && thread.imported_at === undefined
    && !thread.scratch
    && !thread.project_removed
    && downgradeReason !== "not_team_chief_thread";
  const blockedByMcp =
    engineLacksMcp
    || downgradeReason === "engine_without_mcp"
    || downgradeReason === "mcp_bridge_unavailable";
  const quietChiefOn = !blockedByMcp && effectiveCommsMode === "tool_only";

  const toggleQuietChief = () => {
    if (blockedByMcp || commsSaving) return;
    const reqThreadId = thread.id;
    const seq = ++saveSeqRef.current;
    const nextMode: ChiefCommsMode = quietChiefOn ? "standard" : "tool_only";
    setCommsSaving(true);
    void setThreadChiefCommsMode(reqThreadId, nextMode)
      .then((snapshot) => {
        if (threadIdRef.current !== reqThreadId || saveSeqRef.current !== seq) return;
        if (chiefComms?.onSnapshot) {
          setLocalComms(null);
          chiefComms.onSnapshot(snapshot);
        } else {
          setLocalComms(snapshot);
        }
        chiefComms?.onRefresh?.();
        if (nextMode === "tool_only" && snapshot.effective_chief_comms_mode !== "tool_only") {
          const reason = snapshot.chief_comms_downgrade_reason;
          useUi.getState().pushToast(
            reason === "mcp_bridge_unavailable"
              ? "Quiet Chief stayed on Standard because the MCP bridge is unavailable."
              : reason === "engine_without_mcp"
                ? "Quiet Chief stayed on Standard because this engine lacks MCP."
                : "Quiet Chief stayed on Standard for this thread.",
          );
        }
      })
      .catch(() => {
        if (threadIdRef.current !== reqThreadId || saveSeqRef.current !== seq) return;
        useUi.getState().pushToast("Couldn’t update Quiet Chief mode. Try again.");
      })
      .finally(() => {
        if (threadIdRef.current !== reqThreadId || saveSeqRef.current !== seq) return;
        setCommsSaving(false);
      });
  };

  const buildItems = (): MenuItem[] => {
    const archived = Boolean(thread.lifecycle?.archived_at);
    const settled = Boolean(thread.lifecycle?.settled_at);
    const snoozed = Boolean(thread.lifecycle?.snoozed_until);
    const icon = (Glyph: typeof Pencil) => <Glyph size={14} aria-hidden />;
    const quietHint =
      downgradeReason === "mcp_bridge_unavailable"
        ? "Uses Standard · MCP bridge unavailable"
        : blockedByMcp
          ? "Uses Standard · engine lacks MCP"
          : quietChiefOn
            ? "On · applies next turn"
            : "Off · applies next turn";
    const quietTitle =
      downgradeReason === "mcp_bridge_unavailable"
        ? "Requires MCP bridge — this engine automatically uses Standard mode."
        : blockedByMcp
          ? "Requires MCP — this engine automatically uses Standard mode."
          : "Keep Chief's steps in Activity and show only clear updates in chat. Applies on the next turn.";
    const branchLabel = (choice.selected ? plainBranch(choice.selected.branch) : null) ?? phoneActions?.branch ?? overflowActions?.branch ?? null;
    const projectRepo = projectRepos.data?.repositories.find((row) => row.id === thread.project_id) ?? null;
    const publish = resolvePublishState({
      thread,
      project,
      managedBranch,
      projectRepo,
      projectRepoSettled: !projectRepoEnabled || projectRepos.status !== "loading",
      choice,
      branchesStatus: branches.status,
      branches: branches.data ?? undefined,
      threadBranch: branchLabel,
    });
    const gitStatusLabel =
      branches.status === "loading"
        ? "Checking branches…"
        : branches.status === "error"
          ? "Git isn’t available in this repository."
          : null;
    const activeRepoName = choice.multi && choice.selected ? repoLabel(choice.selected.name) : null;
    const gitChildren: MenuItem[] = [
      ...(choice.multi
        ? choice.repos.map((repo, idx) => ({
            label: repoLabel(repo.name),
            ...(idx === 0 ? { heading: "Act on repository" } : {}),
            keepOpen: true,
            radio: true,
            leadCheck: true,
            selected: repo.repo_id === choice.selected?.repo_id,
            ...(repo.trusted ? {} : { shortcut: "Not trusted" }),
            onSelect: () => choice.choose(repo.repo_id),
          }))
        : []),
      ...(gitStatusLabel ? [{ label: gitStatusLabel, disabled: true, separatorBefore: choice.multi }] : []),
      ...PLANS.map(({ label, plan: picked, icon: Icon }, idx) => ({
        label,
        icon: <Icon size={14} aria-hidden />,
        disabled: branches.status !== "ready",
        separatorBefore: idx === 0 && (choice.multi || gitStatusLabel !== null),
        onSelect: () => setGitPlan(picked),
      })),
      {
        label: "Publish repository",
        icon: icon(CloudUpload),
        separatorBefore: true,
        disabled: publish.disabled,
        ...(publish.reason ? { title: publish.reason } : {}),
        onSelect: () => setPublishing(publish.source),
      },
    ];
    const linkedPulls = pullEntry.pulls ?? [];
    const pullFailed =
      linkedPulls.length === 0 &&
      (pullEntry.repos !== null ? pullEntry.failedRepos.length > 0 : pullEntry.pulls === null && pullEntry.failed);
    const pullHint = pullFailed ? "Couldn’t load" : linkedPulls.length > 0 ? chipLabel(linkedPulls) : null;
    const issueHint = cachedIssues.length === 1 ? cachedIssues[0]!.display_key : `Issues ${cachedIssues.length}`;
    const hint = (label: string, sub: string | null) => sub ? <span className="session-follow-menu">{label}<small>{sub}</small></span> : undefined;
    const overflowItems: MenuItem[] = [
      ...(overflowGit && branchLabel ? [{
        label: "Branch", icon: icon(GitBranch), disabled: thread.active_run !== null,
        title: thread.active_run !== null ? "Stop the running work first" : branchLabel,
        content: hint("Branch", branchLabel),
        onSelect: () => { if (phoneActions?.onOpenBranch) phoneActions.onOpenBranch(); else runHandlers("composer.branch"); },
      }] : []),
      ...(overflowGit && !thread.active_run ? [{ label: "Git…", icon: icon(GitCommitHorizontal), content: hint("Git…", activeRepoName), children: gitChildren }] : []),
      ...(phoneEnabled || (overflowActions?.prs && (linkedPulls.length > 0 || pullFailed))
        ? [{ label: "Pull requests", icon: icon(GitPullRequest), content: hint("Pull requests", pullHint), onSelect: () => setPopover({ kind: "pulls", sheet: isPhone || (phoneEnabled && !overflowActions) }) }] : []),
      ...(overflowIssues && cachedIssues.length > 0
        ? [{ label: "Issues", icon: icon(CircleDot), content: hint("Issues", issueHint), onSelect: () => setPopover({ kind: "issues", sheet: isPhone }) }] : []),
      ...(overflowRepos && repos !== null && repos.length >= 2
        ? [{ label: "Repositories", icon: icon(FolderGit2), content: hint("Repositories", `Repos ${repos.length}`), onSelect: () => setPopover({ kind: "repos", sheet: isPhone }) }] : []),
    ].map((item, at) => (at === 0 ? { ...item, separatorBefore: true } : item));
    const leading: MenuItem[] = [
      { label: sessionLabel, icon: icon(crewPreview ? FileText : ListChecks), onSelect: () => setSession(true),
        content: sessionHint ? <span className="session-follow-menu">{sessionLabel}<small>{sessionHint}</small></span> : undefined },
      { label: "Linked threads", icon: icon(Network), onSelect: () => setLinkedOpen(true) },
      ...(onToggleDetails ? [{ label: "Details", icon: icon(Info), onSelect: onToggleDetails }] : []),
      ...(onToggleTerminal ? [{ label: "Terminal", icon: icon(SquareTerminal), onSelect: onToggleTerminal }] : []),
      ...(onOpenMemory ? [{ label: "Memory", icon: icon(Brain), onSelect: onOpenMemory }] : []),
      ...(eligibleChiefThread
        ? [{
            label: "Quiet Chief (comms only)",
            icon: icon(MessageSquareOff),
            checkbox: true,
            selected: quietChiefOn,
            disabled: blockedByMcp || commsSaving,
            title: quietTitle,
            separatorBefore: true,
            content: <span className="session-follow-menu">Quiet Chief (comms only)<small>{quietHint}</small></span>,
            onSelect: toggleQuietChief,
          }]
        : []),
      {
        label: "Screen-sharing privacy mode",
        icon: icon(privacyMode ? EyeOff : Shield),
        checkbox: true,
        selected: privacyMode,
        shortcut: privacyShortcut,
        onSelect: () => togglePrivacyMode(),
      },
      ...overflowItems,
    ];
    return [
      ...leading,
      settled
        ? { label: "Un-settle", icon: icon(CircleCheck), separatorBefore: true, onSelect: () => void unsettleThreads([thread]) }
        : { label: "Settle", icon: icon(CircleCheck), separatorBefore: true, onSelect: () => void settleThreads([thread]) },
      snoozed
        ? { label: "Wake", icon: icon(Clock), onSelect: () => void wakeThreads([thread]) }
        : { label: "Snooze…", icon: icon(Clock), children: snoozeChildren([thread], presets) },
      { label: "Rename", icon: icon(Pencil), separatorBefore: true, onSelect: () => setRenaming(true) },
      { label: "Copy folder path", icon: icon(Copy), onSelect: () => void copyText(thread.cwd, "Folder path copied") },
      { label: "Export transcript", icon: icon(Download), onSelect: () => startTranscriptExport(thread) },
      archived
        ? {
            label: "Unarchive",
            icon: icon(ArchiveRestore),
            disabled: thread.project_removed === true,
            title: thread.project_removed ? "Add the project folder back to unarchive this thread" : undefined,
            onSelect: () => void unarchiveThread(thread),
          }
        : { label: "Archive", icon: icon(Archive), disabled: thread.active_run !== null, onSelect: () => void archiveThreads([thread]) },
      // On Windows the window's File, Edit, View and Window commands live here instead of in the bar.
      ...(menu?.appItems ? [{ label: "App menu", icon: icon(AppWindow), separatorBefore: true, children: menu.appItems }] : []),
      {
        label: "Delete thread",
        icon: icon(Trash2),
        destructive: true,
        disabled: busy,
        title: busy ? "Stop the running work in this thread, its side chats and its children first" : undefined,
        separatorBefore: true,
        onSelect: () => setDeleting(true),
      },
    ];
  };
  const menuAnchor = button.current?.querySelector("button") ?? button.current;
  const popoverMeta = popover?.kind === "pulls" ? {
    label: "Pull requests", title: "Pull requests", asSheet: popover.sheet, closeNow: !overflowPulls || (popover.sheet && !isPhone && !phoneEnabled),
    render: (dismiss: () => void, asSheet: boolean) => <PullList thread={thread} sheet={asSheet} keepOpenWhenEmpty focusFirst onOpen={dismiss} />,
  } : popover?.kind === "issues" ? {
    label: "Issues", title: cachedIssues.length === 1 ? "Issue" : `${cachedIssues.length} linked issues`, asSheet: popover.sheet, closeNow: !overflowIssues || (popover.sheet && !isPhone),
    render: (dismiss: () => void, asSheet: boolean) => menuAnchor ? <IssueList anchor={menuAnchor} thread={thread} sheet={asSheet} onOpen={dismiss} /> : null,
  } : popover?.kind === "repos" && repos ? {
    label: "Repositories", title: "Repositories", asSheet: popover.sheet, closeNow: !overflowRepos || (popover.sheet && !isPhone),
    render: () => <RepoList thread={thread} repos={repos} reload={reloadRepos} />,
  } : null;
  return (
    <div ref={button} className="menu-anchor">
      <IconButton
        label="Thread menu"
        aria-description={sessionHint ? `${sessionLabel} · ${sessionHint}` : undefined}
        data-details-toggle
        aria-haspopup="menu"
        aria-expanded={menu !== null}
        pressed={menu !== null}
        {...appCapture.handlers(menu !== null)}
        onClick={(event) => {
          const appItems = (appCapture.take(event.currentTarget) ?? appMenu?.capture(null))?.() ?? null;
          const rect = event.currentTarget.getBoundingClientRect();
          // Kept inside the window, whatever the layout puts the button beside.
          const x = Math.min(Math.max(rect.right - MENU_WIDTH, 8), window.innerWidth - MENU_WIDTH - 8);
          setMenu(menu ? null : { x, y: rect.bottom + 4, appItems });
        }}
      >
        <Ellipsis size={16} aria-hidden />
      </IconButton>
      <Presence>{menu ? <Menu x={menu.x} y={menu.y} label="Thread menu" items={buildItems()} onClose={() => setMenu(null)} /> : null}</Presence>
      {session ? <SessionPlanDialog key={thread.id} threadId={thread.id} bots={bots} onClose={() => setSession(false)} /> : null}
      {linkedOpen ? (
        <Dialog title="Linked threads" onClose={() => setLinkedOpen(false)}>
          <FamilyPanel thread={thread} />
        </Dialog>
      ) : null}
      {gitPlan ? (
        <GitActionDialog
          thread={thread}
          plan={gitPlan}
          repo={choice.selected ? { id: choice.repoId, repoId: choice.selected.repo_id, name: repoLabel(choice.selected.name) } : undefined}
          onClose={() => setGitPlan(null)}
        />
      ) : null}
      {publishing ? <PublishDialog thread={thread} source={publishing} onClose={() => setPublishing(null)} /> : null}
      {popoverMeta && menuAnchor ? (
        <ToolbarPopover
          key={popoverMeta.label}
          anchor={menuAnchor}
          triggerLabel="Thread menu"
          label={popoverMeta.label}
          layout={popoverMeta.asSheet ? "sheet" : "popover"}
          width={392}
          closeNow={popoverMeta.closeNow}
          onClose={() => {
            const closing = popover;
            setPopover((cur) => (cur === closing ? null : cur));
          }}
        >
          {(dismiss) =>
            popoverMeta.asSheet ? (
              <>
                <div className="pulls-sheet-top" data-sheet-handle>
                  <span className="pulls-grab" aria-hidden />
                  <div className="pulls-sheet-head">
                    <b>{popoverMeta.title}</b>
                    <IconButton label="Close" onClick={dismiss}>
                      <X size={14} aria-hidden />
                    </IconButton>
                  </div>
                </div>
                <div className="pulls-sheet-body">{popoverMeta.render(dismiss, true)}</div>
              </>
            ) : (
              popoverMeta.render(dismiss, false)
            )
          }
        </ToolbarPopover>
      ) : null}
      {renaming ? <RenameThreadDialog thread={thread} onClose={() => setRenaming(false)} /> : null}
      {deleting ? (
        <ConfirmDialog
          title={`Delete “${thread.title}”?`}
          confirmLabel="Delete thread"
          tone="danger"
          onClose={() => setDeleting(false)}
          onConfirm={() => deleteThreadNow(thread)}
        >
          <p>Its messages, checkpoints, side chats, and child threads are deleted. Worktree changes stay.</p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}
