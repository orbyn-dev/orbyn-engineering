import { Archive, ArchiveRestore, Brain, CircleCheck, Clock, Copy, Download, Ellipsis, EyeOff, FileText, Info, ListChecks, MessageSquareOff, Network, Pencil, Shield, SquareTerminal, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { setThreadChiefCommsMode, useCrewFlag, useCrewProfiles } from "../../crew";
import { FamilyPanel } from "../../family";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";
import { api } from "../api";
import { SCREEN_SHARE_PRIVACY_SHORTCUT, useScreenSharePrivacy } from "../../../lib/privacy/screenSharePrivacy";
import { useAsync } from "../../../lib/useAsync";
import { formatShortcut } from "../../../product/shell/shortcuts";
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

/** The thread's own menu at the right of its header: Session, Details, Terminal, Memory (when provided), then Settle and Snooze, Rename, Copy folder path, Export transcript, Archive (or Unarchive) and Delete thread. */
export function ThreadHeaderMenu({
  thread,
  bots,
  sessionHint,
  chiefComms,
  onToggleDetails,
  onToggleTerminal,
  onOpenMemory,
}: {
  thread: Thread;
  bots?: readonly DelegatedBotSummary[];
  sessionHint?: string | null;
  chiefComms?: ThreadChiefCommsMenuState;
  onToggleDetails?(): void;
  onToggleTerminal?(): void;
  onOpenMemory?(): void;
}) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [session, setSession] = useState(false);
  const [linkedOpen, setLinkedOpen] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [deleting, setDeleting] = useState(false);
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
  const engine = useWorkspace((state) => engineById(state.engines.data, thread.engine));
  const button = useRef<HTMLDivElement>(null);
  const threadIdRef = useRef(thread.id);
  threadIdRef.current = thread.id;
  const saveSeqRef = useRef(0);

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
    ];
    return [
      ...leading,
      settled
        ? { label: "Un-settle", icon: icon(CircleCheck), separatorBefore: leading.length > 0, onSelect: () => void unsettleThreads([thread]) }
        : { label: "Settle", icon: icon(CircleCheck), separatorBefore: leading.length > 0, onSelect: () => void settleThreads([thread]) },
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
  return (
    <div ref={button} className="menu-anchor">
      <IconButton
        label="Thread menu"
        aria-description={sessionHint ? `${sessionLabel} · ${sessionHint}` : undefined}
        data-details-toggle
        aria-haspopup="menu"
        aria-expanded={menu !== null}
        pressed={menu !== null}
        onClick={(event) => {
          const rect = event.currentTarget.getBoundingClientRect();
          // Kept inside the window, whatever the layout puts the button beside.
          const x = Math.min(Math.max(rect.right - MENU_WIDTH, 8), window.innerWidth - MENU_WIDTH - 8);
          setMenu(menu ? null : { x, y: rect.bottom + 4 });
        }}
      >
        <Ellipsis size={16} aria-hidden />
      </IconButton>
      <Presence>{menu ? <Menu {...menu} label="Thread menu" items={buildItems()} onClose={() => setMenu(null)} /> : null}</Presence>
      {session ? <SessionPlanDialog key={thread.id} threadId={thread.id} bots={bots} onClose={() => setSession(false)} /> : null}
      {linkedOpen ? (
        <Dialog title="Linked threads" onClose={() => setLinkedOpen(false)}>
          <FamilyPanel thread={thread} />
        </Dialog>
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
