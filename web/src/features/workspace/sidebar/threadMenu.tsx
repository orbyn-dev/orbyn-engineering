import {
  Archive,
  CircleCheck,
  Clock,
  Copy,
  Download,
  Folder,
  FolderInput,
  FolderTree,
  GitBranch,
  Hash,
  Link,
  Mail,
  MailOpen,
  Pencil,
  Pin,
  Search,
  PinOff,
  RefreshCw,
  Settings,
  SlidersHorizontal,
  SquarePen,
  Trash2,
} from "lucide-react";
import { runHandlersOrQueue } from "../../../product/shell/shortcuts";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Thread } from "../../../api/types";
import type { SnoozePreset } from "../../../generated/SnoozePreset";
import { navigate } from "../../../product/state/route";
import { useDraftStore, worktreePurpose } from "../../../product/state/draftStore";
import { Field } from "../../../ui/controls";
import { NativeButton } from "../../../ui/native";
import { tabKeys } from "../../../ui/tabKeys";
import { Dialog } from "../../../ui/Dialog";
import type { MenuItem } from "../../../ui/Menu";
import { copyText } from "../../../product/ui/copyText";
import { exportThreadTranscript } from "../../../product/state/transcriptExport";
import { ensureTranscriptHost, hasTranscriptHostLoader, isTranscriptHostLoaded } from "../crewShell";
import {
  archiveThreads,
  copyReference,
  pinThreads,
  regenerateTitles,
  setAutoSettle,
  setUnread,
  renameThread,
  settleThreads,
  snoozeThreads,
  turnIntoProject,
  unpinThreads,
  unsettleThreads,
  wakeThreads,
} from "./threadActions";

const icon = (Glyph: typeof Pin) => <Glyph size={14} aria-hidden />;

const whenLabel = (at: Date) =>
  at.toLocaleString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit" });

export function snoozeChildren(
  threads: readonly Thread[],
  presets: readonly SnoozePreset[],
  onCustom?: () => void,
): MenuItem[] {
  return [
    ...presets.map((preset) => {
      const until = new Date(Date.now() + preset.minutes * 60_000);
      return {
        label: `${preset.label} (${whenLabel(until)})`,
        onSelect: () => void snoozeThreads(threads, new Date(Date.now() + preset.minutes * 60_000)),
      };
    }),
    ...(onCustom ? [{ label: "Custom…", separatorBefore: true, onSelect: onCustom }] : []),
  ];
}

export interface ThreadMenuInput {
  thread: Thread;
  branch: string | null;
  projectName: string;
  filterActive: boolean;
  presets: readonly SnoozePreset[];
  onRename(): void;
  onCustomSnooze(threads: Thread[]): void;
  onDelete(threads: Thread[]): void;
  onFilter(): void;
}

export function threadMenuItems(input: ThreadMenuInput): MenuItem[] {
  const { thread, branch, presets } = input;
  const lifecycle = thread.lifecycle;
  const running = thread.active_run !== null;
  const snoozed = Boolean(lifecycle?.snoozed_until);
  return [
    ...(branch && !thread.worktree
      ? [
          {
            label: `New chat on ${branch}`,
            icon: icon(SquarePen),
            onSelect: () => navigate({ name: "new", projectId: thread.project_id }),
          },
        ]
      : []),
    ...(thread.worktree
      ? [
          {
            label: "New chat in this worktree",
            icon: icon(SquarePen),
            onSelect: () => {
              useDraftStore.getState().setReuseWorktree(worktreePurpose(thread.worktree?.path ?? ""));
              navigate({ name: "new", projectId: thread.project_id });
            },
          },
        ]
      : []),
    lifecycle?.pinned_at
      ? { label: "Unpin chat", icon: icon(PinOff), onSelect: () => void unpinThreads([thread]) }
      : { label: "Pin chat", icon: icon(Pin), onSelect: () => void pinThreads([thread]) },
    lifecycle?.settled_at
      ? { label: "Un-settle chat", icon: icon(CircleCheck), onSelect: () => void unsettleThreads([thread]) }
      : { label: "Settle chat", icon: icon(CircleCheck), onSelect: () => void settleThreads([thread]) },
    snoozed
      ? { label: "Wake chat", icon: icon(Clock), onSelect: () => void wakeThreads([thread]) }
      : {
          label: "Snooze",
          icon: icon(Clock),
          children: snoozeChildren([thread], presets, () => input.onCustomSnooze([thread])),
        },
    {
      label: "Find in chat",
      icon: icon(Search),
      separatorBefore: true,
      onSelect: () => {
        navigate({ name: "thread", id: thread.id });
        // The thread screen is a lazy chunk: if it has not registered chat.find yet, the command waits for it.
        setTimeout(() => runHandlersOrQueue("chat.find"));
      },
    },
    { label: "Rename chat", icon: icon(Pencil), separatorBefore: true, onSelect: input.onRename },
    { label: "Regenerate title", icon: icon(RefreshCw), onSelect: () => void regenerateTitles([thread]) },
    lifecycle?.unread
      ? { label: "Mark read", icon: icon(MailOpen), onSelect: () => void setUnread([thread], false) }
      : { label: "Mark unread", icon: icon(Mail), onSelect: () => void setUnread([thread], true) },
    ...(thread.scratch
      ? [
          {
            label: "Turn into project",
            icon: icon(FolderInput),
            disabled: running,
            onSelect: () => void turnIntoProject(thread),
          },
        ]
      : [
          {
            label: input.filterActive ? "Show all projects" : `Filter by ${input.projectName}`,
            icon: icon(FolderTree),
            onSelect: input.onFilter,
          },
        ]),
    {
      label: "Auto-settle behavior",
      icon: icon(SlidersHorizontal),
      children: [
        {
          label: "Enabled",
          selected: lifecycle?.auto_settle !== false,
          onSelect: () => void setAutoSettle(thread, "enabled"),
        },
        {
          label: "Disabled",
          selected: lifecycle?.auto_settle === false,
          onSelect: () => void setAutoSettle(thread, "disabled"),
        },
      ],
    },
    {
      label: "Copy",
      icon: icon(Copy),
      separatorBefore: true,
      children: [
        { label: "Reference", icon: icon(Link), onSelect: () => void copyReference(thread) },
        { label: "Path", icon: icon(Folder), onSelect: () => void copyText(thread.cwd, "Copied path") },
        ...(branch
          ? [{ label: "Branch", icon: icon(GitBranch), onSelect: () => void copyText(branch, "Copied branch") }]
          : []),
        { label: "Chat ID", icon: icon(Hash), onSelect: () => void copyText(thread.id, "Copied chat ID") },
      ],
    },
    {
      label: "Export transcript",
      icon: icon(Download),
      onSelect: () => {
        if (!hasTranscriptHostLoader() || isTranscriptHostLoaded()) {
          exportThreadTranscript(thread);
          return;
        }
        void ensureTranscriptHost().then((loaded) => {
          if (loaded) exportThreadTranscript(thread);
        });
      },
    },
    ...(thread.scratch
      ? []
      : [
          {
            label: "Project settings",
            icon: icon(Settings),
            onSelect: () => navigate({ name: "settings", section: "projects" }),
          },
        ]),
    {
      label: "Archive chat",
      icon: icon(Archive),
      separatorBefore: true,
      disabled: running,
      onSelect: () => void archiveThreads([thread]),
    },
    {
      label: "Delete",
      icon: icon(Trash2),
      destructive: true,
      disabled: running,
      onSelect: () => input.onDelete([thread]),
    },
  ];
}

export function bulkMenuItems(
  threads: Thread[],
  presets: readonly SnoozePreset[],
  onCustomSnooze: (threads: Thread[]) => void,
  onDelete: (threads: Thread[]) => void,
): MenuItem[] {
  const count = threads.length;
  const pinned = threads.filter((thread) => thread.lifecycle?.pinned_at);
  const unread = threads.filter((thread) => thread.lifecycle?.unread);
  const read = threads.filter((thread) => !thread.lifecycle?.unread);
  const settling = threads.filter((thread) => !thread.lifecycle?.settled_at);
  return [
    ...(pinned.length > 0
      ? [{ label: `Unpin (${pinned.length})`, onSelect: () => void unpinThreads(pinned) }]
      : []),
    { label: `Settle (${count})`, disabled: settling.length === 0, onSelect: () => void settleThreads(settling) },
    {
      label: `Snooze (${count})`,
      children: snoozeChildren(threads, presets, () => onCustomSnooze(threads)),
    },
    { label: `Regenerate titles (${count})`, onSelect: () => void regenerateTitles(threads) },
    ...(unread.length ? [{ label: `Mark read (${unread.length})`, onSelect: () => void setUnread(unread, false) }] : []),
    ...(read.length ? [{ label: `Mark unread (${read.length})`, onSelect: () => void setUnread(read, true) }] : []),
    {
      label: `Delete (${count})`,
      destructive: true,
      disabled: threads.some((thread) => thread.active_run !== null),
      onSelect: () => onDelete(threads),
    },
  ];
}

const pad = (value: number) => String(value).padStart(2, "0");

const localInput = (at: Date) =>
  `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}T${pad(at.getHours())}:${pad(at.getMinutes())}`;

export const threadRowLink = (container: ParentNode | null, threadId: string): HTMLElement | null =>
  container?.querySelector<HTMLElement>(`[data-thread-item="${CSS.escape(threadId)}"] a.thread-row`) ?? null;

export const isElementVisible = (element: Element | null | undefined): element is HTMLElement => {
  if (!element || !element.isConnected || !(element instanceof HTMLElement)) return false;
  if (element.closest("[inert], [hidden]")) return false;
  if (element.matches(":disabled")) return false;
  const style = getComputedStyle(element);
  if (style.display === "none" || style.visibility === "hidden") return false;
  if (element.checkVisibility && style.display !== "contents") return element.checkVisibility();
  for (let parent = element.parentElement; parent; parent = parent.parentElement) {
    if (getComputedStyle(parent).display === "none") return false;
  }
  return true;
};

export interface SidebarMenuState {
  x: number;
  y: number;
  label: string;
  items: MenuItem[];
  threadId?: string;
  kind?: "row" | "snooze";
  trigger?: HTMLElement;
  hash?: string;
}

export function useSidebarMenu(tree: React.RefObject<HTMLDivElement | null>) {
  const [menu, setMenu] = useState<SidebarMenuState | null>(null);
  const menuRef = useRef(menu);
  menuRef.current = menu;
  useEffect(() => {
    if (menu) void ensureTranscriptHost();
  }, [menu]);
  const closeMenu = useCallback(() => {
    const current = menuRef.current;
    if (current?.kind === "snooze" && current.hash === window.location.hash) {
      fallbackToThreadRowLink(tree.current, current.threadId, current.trigger);
    }
    setMenu(null);
  }, [tree]);
  return { menu, setMenu, closeMenu };
}

export const threadLinkFallback = (
  threads: readonly Thread[],
  container?: ParentNode | null | (() => ParentNode | null),
) => () => {
  const root = (typeof container === "function" ? container() : container) ?? document;
  for (const entry of threads) {
    const link = threadRowLink(root, entry.id);
    if (link) return link;
  }
  return null;
};

/** Falls back to the thread's own chat link if its Snooze button remained in the DOM but became hidden. */
function fallbackToThreadRowLink(
  container: ParentNode | null,
  threadId: string | undefined,
  trigger: HTMLElement | undefined,
) {
  if (!threadId || !trigger || !trigger.isConnected || isElementVisible(trigger)) return;
  const active = document.activeElement;
  if (active instanceof Element && active.closest("[data-menu-root]")) return;
  const isFocusReturnFallback =
    !active ||
    active === document.body ||
    active === document.documentElement ||
    (active instanceof Element &&
      !active.closest("dialog[open], [aria-modal='true']:not(.sidebar-drawer)") &&
      (Boolean(container?.contains(active)) || active.matches("main, [role='main']")));
  if (!isFocusReturnFallback) return;
  const rowLink = threadRowLink(container, threadId);
  if (rowLink && isElementVisible(rowLink) && active !== rowLink && !rowLink.contains(active)) {
    rowLink.focus({ preventScroll: true });
  }
}

/** The design's Rename thread dialog: one field, Cancel and Save. Enter saves; Escape cancels. */
export function RenameThreadDialog({
  thread,
  fallbackFocus,
  onClose,
}: {
  thread: Thread;
  fallbackFocus?: () => HTMLElement | null;
  onClose(): void;
}) {
  const [value, setValue] = useState(thread.title);
  const next = value.trim();
  const save = () => {
    if (!next) return;
    if (next !== thread.title) void renameThread(thread, next);
    onClose();
  };
  return (
    <Dialog
      title="Rename chat"
      fallbackFocus={fallbackFocus ?? threadLinkFallback([thread])}
      onClose={onClose}
      footer={
        <>
          <NativeButton onClick={onClose}>Cancel</NativeButton>
          <NativeButton variant="primary" disabled={!next} onClick={save}>
            Save
          </NativeButton>
        </>
      }
    >
      <form
        className="rename-form"
        onSubmit={(event) => {
          event.preventDefault();
          save();
        }}
      >
        <input
          className="dialog-field"
          aria-label="Chat title"
          data-dialog-focus
          value={value}
          autoComplete="off"
          onFocus={(event) => event.currentTarget.select()}
          onChange={(event) => setValue(event.target.value)}
        />
      </form>
    </Dialog>
  );
}

export function CustomSnoozeDialog({
  threads,
  fallbackFocus,
  onClose,
}: {
  threads: Thread[];
  fallbackFocus?: () => HTMLElement | null;
  onClose(): void;
}) {
  const [mode, setMode] = useState<"time" | "duration">("time");
  const [time, setTime] = useState(() => localInput(new Date(Date.now() + 3_600_000)));
  const [hours, setHours] = useState("1");
  const until = mode === "time" ? new Date(time) : new Date(Date.now() + Number(hours) * 3_600_000);
  const valid = !Number.isNaN(until.getTime()) && until.getTime() > Date.now();
  return (
    <Dialog
      title="Custom snooze"
      fallbackFocus={fallbackFocus ?? threadLinkFallback(threads)}
      onClose={onClose}
      footer={
        <>
          <NativeButton variant="ghost" onClick={onClose}>
            Cancel
          </NativeButton>
          <NativeButton
            variant="primary"
            disabled={!valid}
            onClick={() => {
              void snoozeThreads(threads, until);
              onClose();
            }}
          >
            Snooze
          </NativeButton>
        </>
      }
    >
      <div
        className="route-tabs"
        role="tablist"
        aria-label="Schedule type"
        onKeyDown={(event) => tabKeys(event, (index) => setMode(index === 0 ? "time" : "duration"))}
      >
        {(["time", "duration"] as const).map((entry) => (
          <button
            key={entry}
            type="button"
            role="tab"
            aria-selected={mode === entry}
            tabIndex={mode === entry ? 0 : -1}
            onClick={() => setMode(entry)}
          >
            {entry === "time" ? "Date and time" : "Duration"}
          </button>
        ))}
      </div>
      {mode === "time" ? (
        <Field label="Wake at">
          {(props) => (
            <input {...props} type="datetime-local" value={time} onChange={(event) => setTime(event.target.value)} />
          )}
        </Field>
      ) : (
        <Field label="Hours">
          {(props) => (
            <input
              {...props}
              type="number"
              min="1"
              max="720"
              value={hours}
              onChange={(event) => setHours(event.target.value)}
            />
          )}
        </Field>
      )}
    </Dialog>
  );
}
