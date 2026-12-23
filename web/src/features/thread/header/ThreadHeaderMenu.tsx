import { Archive, ArchiveRestore, Brain, CircleCheck, Clock, Copy, Download, Ellipsis, EyeOff, FileText, Info, ListChecks, Network, Pencil, Shield, SquareTerminal, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import { useCrewFlag } from "../../crew";
import { FamilyPanel } from "../../family";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";
import { api } from "../api";
import { SCREEN_SHARE_PRIVACY_SHORTCUT, useScreenSharePrivacy } from "../../../lib/privacy/screenSharePrivacy";
import { useAsync } from "../../../lib/useAsync";
import { formatShortcut } from "../../../product/shell/shortcuts";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { IconButton } from "../../../ui/controls";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { archiveThreads, deleteThreadNow, settleThreads, unarchiveThread, unsettleThreads, wakeThreads } from "../../workspace";
import { copyText } from "../../../product/ui/copyText";
import { RenameThreadDialog, snoozeChildren } from "../../workspace";
import { startTranscriptExport } from "../transcriptFile/exportAction";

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

/** The thread's own menu at the right of its header: Session, Details, Terminal, Memory (when provided), then Settle and Snooze, Rename, Copy folder path, Export transcript, Archive (or Unarchive) and Delete thread. */
export function ThreadHeaderMenu({
  thread,
  bots,
  sessionHint,
  onToggleDetails,
  onToggleTerminal,
  onOpenMemory,
}: {
  thread: Thread;
  bots?: readonly DelegatedBotSummary[];
  sessionHint?: string | null;
  onToggleDetails?(): void;
  onToggleTerminal?(): void;
  onOpenMemory?(): void;
}) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [session, setSession] = useState(false);
  const [linkedOpen, setLinkedOpen] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const crewPreview = useCrewFlag();
  const { enabled: privacyMode, toggle: togglePrivacyMode } = useScreenSharePrivacy();
  const privacyShortcut = formatShortcut(SCREEN_SHARE_PRIVACY_SHORTCUT);
  const sessionLabel = crewPreview ? "Session plan" : "Session";
  const threads = useWorkspace((state) => state.threads);
  const button = useRef<HTMLDivElement>(null);
  // Only fetch snooze presets and construct menu items when the menu is open, so thread switches stay lightweight.
  const settings = useAsync("server-settings", (signal) => api.settings(signal), {
    keep: true,
    enabled: menu !== null,
  });
  const presets = settings.data?.snooze_presets ?? [];
  const busy = familyOf(thread, threads).some((member) => member.active_run !== null);
  const buildItems = (): MenuItem[] => {
    const archived = Boolean(thread.lifecycle?.archived_at);
    const settled = Boolean(thread.lifecycle?.settled_at);
    const snoozed = Boolean(thread.lifecycle?.snoozed_until);
    const icon = (Glyph: typeof Pencil) => <Glyph size={14} aria-hidden />;
    const leading: MenuItem[] = [
      { label: sessionLabel, icon: icon(crewPreview ? FileText : ListChecks), onSelect: () => setSession(true),
        content: sessionHint ? <span className="session-follow-menu">{sessionLabel}<small>{sessionHint}</small></span> : undefined },
      { label: "Linked threads", icon: icon(Network), onSelect: () => setLinkedOpen(true) },
      ...(onToggleDetails ? [{ label: "Details", icon: icon(Info), onSelect: onToggleDetails }] : []),
      ...(onToggleTerminal ? [{ label: "Terminal", icon: icon(SquareTerminal), onSelect: onToggleTerminal }] : []),
      ...(onOpenMemory ? [{ label: "Memory", icon: icon(Brain), onSelect: onOpenMemory }] : []),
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
