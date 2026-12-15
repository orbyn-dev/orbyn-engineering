import { ChevronDown, ChevronRight, CircleDashed, FileCode2, Folder, FolderOpen, GitBranch, MoreHorizontal } from "lucide-react";
import { memo, type CSSProperties, type DragEvent, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { compactAge } from "../../../lib/format";
import { useWaited } from "../../../lib/motion";
import { useThreadWaiting } from "../../../product/state/waitingThreads";
import { attentionRank } from "../sidebar/groups";
import { CHANGE, MAX_DEPTH, crumb, type FileMention, type Row } from "./model";
import { ChangeLetter, MiddleName } from "./ChangeLetter";
import { FILE_MENTION_REPO_TYPE, FILE_MENTION_TYPE } from "../../../product/composer/skillMention";
import { NativeButton, StatusPill } from "../../../ui/native";
import { FileOpField } from "./FileOpField";
import type { RenameView } from "./useFileOps";

export function ThreadStatus({ thread }: { thread: NonNullable<Row["thread"]> }) {
  const waiting = useThreadWaiting(thread.id);
  if (attentionRank(thread, waiting) === 0) return <span className="n"><span className="status-dot tone-warn" role="img" aria-label="Needs you" /></span>;
  if (thread.active_run) return <span className="n"><CircleDashed size={12} strokeWidth={1.25} className="spin" role="img" aria-label="Working" /></span>;
  if (thread.last_run_state === "failed") return <StatusPill tone="failed" label="Failed" className="x2failed" />;
  return <span className="n">{compactAge(thread.updated_at)}</span>;
}

/** Quiet placeholder rows, drawn only if the read outlasts 400 ms; a quicker one shows nothing. */
function LoadingRow({ label, common }: { label: string; common: object }) {
  const slow = useWaited(true);
  return (
    <div {...common} role="treeitem" aria-disabled="true" aria-label={label} tabIndex={-1}>
      {slow ? (
        <>
          <div className="x2sk" />
          <div className="x2sk" />
        </>
      ) : null}
    </div>
  );
}

export interface RowHandlers {
  onActivate(row: Row, event: MouseEvent | KeyboardEvent): void;
  onMenu(row: Row, x: number, y: number): void;
  onFocus(row: Row): void;
  /** The row began the private move drag, which the mention drag never carries. */
  onMoveStart?(event: DragEvent<HTMLDivElement>, rowKey: string): void;
  onMoveEnd?(): void;
  /** The pointer that pressed the row; a touch never starts a move drag. */
  onPointerType?(rowKey: string, type: string): void;
}

/** One line of the tree. Click opens or folds; a file opens as a tab; the row is one tab stop, moved by the arrows. */
export const ExplorerRow = memo(function ExplorerRow({
  row,
  selected,
  focusable,
  menuOpen,
  drag,
  move,
  moving,
  dropTarget,
  place,
  rename,
  handlers,
}: {
  row: Row;
  selected: boolean;
  focusable: boolean;
  menuOpen: boolean;
  /** A file the open thread's message can name can be dragged into it: its path, and another repository's identity. */
  drag: FileMention | null;
  /** A file or folder of the open thread's own checkout can be dragged to move it. */
  move: boolean;
  /** Its move is out: the row is dimmed and no other drag starts. */
  moving: boolean;
  /** The valid folder under the pointer: the selected row with the move ring. */
  dropTarget: boolean;
  /** Its place among its siblings, for a list that draws only some of its rows. */
  place?: { pos: number; size: number };
  /** This row's label is being renamed: draw the field in its place. */
  rename?: RenameView;
  handlers: RowHandlers;
}) {
  const style = { "--d": Math.min(row.depth, MAX_DEPTH) } as CSSProperties;
  const common = { "data-key": row.key, style, tabIndex: focusable ? 0 : -1, onFocus: () => handlers.onFocus(row) } as const;

  if (row.kind === "loading") return <LoadingRow label={row.label} common={common} />;
  if (row.kind === "empty" || row.kind === "capped") {
    return (
      <div {...common} className="x2r x2note" role="treeitem" aria-disabled="true" aria-level={row.depth + 1} tabIndex={-1}>
        <span className="nm">{row.label}</span>
      </div>
    );
  }
  if (row.kind === "error") {
    return (
      <div {...common} className="x2banner err" role="treeitem" aria-disabled="true" aria-level={row.depth + 1} aria-label={row.label} tabIndex={-1}>
        <span className="berr">{row.label}</span>
        <NativeButton
          variant="ghost"
          size="sm"
          className="x2-inline-btn"
          title={row.title}
          onClick={(event) => handlers.onActivate(row, event)}
        >
          Try again
        </NativeButton>
      </div>
    );
  }
  if (row.kind === "more") {
    return (
      <div {...common} className="x2r x2more" role="treeitem" aria-level={row.depth + 1} onClick={(event) => handlers.onActivate(row, event)}>
        <span className="nm">{row.label}</span>
      </div>
    );
  }

  const expandable = row.kind === "project" || row.kind === "group" || row.kind === "dir" || row.kind === "repo" || (row.kind === "worktree" && !row.missing);
  const cls = ["x2r", row.kind === "thread" ? "x2t" : "", row.kind === "group" ? "x2g" : "", selected ? "on" : "", row.current ? "cur" : "", menuOpen ? "mopen" : "", row.missing ? "xg-miss" : "", row.change === "conflicted" ? "xg-c" : "", row.change === "deleted" ? "xg-d" : "", rename ? "x2r-edit" : "", moving ? "x2r-moving" : "", dropTarget ? "x2r-drop" : ""]
    .filter(Boolean)
    .join(" ");
  const deep = row.depth > MAX_DEPTH;
  const title = deep && row.path ? `${row.label} · ${crumb(row.path)}` : row.title ?? row.label;
  return (
    <div
      {...common}
      className={cls}
      role="treeitem"
      aria-level={row.depth + 1}
      aria-expanded={expandable ? row.open : undefined}
      aria-selected={selected}
      // A name split for the narrow bar is read whole, with its change.
      aria-label={row.kind === "file" ? `${row.label}${row.change && CHANGE[row.change] ? `, ${CHANGE[row.change]!.label}` : ""}` : row.missing ? `${row.label}, missing from disk` : undefined}
      title={title}
      aria-posinset={place?.pos}
      aria-setsize={place?.size}
      draggable={drag !== null || move || undefined}
      onDragStart={drag !== null || move ? (event) => {
        if (drag !== null) {
          event.dataTransfer.setData(FILE_MENTION_TYPE, drag.path);
          // Another repository's file carries its client-only id and name too, so the message names `<name>/<path>`.
          if (drag.repoId !== undefined && drag.repoName !== undefined) {
            event.dataTransfer.setData(FILE_MENTION_REPO_TYPE, JSON.stringify({ repoId: drag.repoId, repoName: drag.repoName }));
          }
        }
        if (move) handlers.onMoveStart?.(event, row.key);
      } : undefined}
      onDragEnd={drag !== null || move ? () => handlers.onMoveEnd?.() : undefined}
      onPointerDown={move ? (event: PointerEvent<HTMLDivElement>) => handlers.onPointerType?.(row.key, event.pointerType) : undefined}
      onClick={(event) => handlers.onActivate(row, event)}
      onContextMenu={(event) => {
        if (row.kind !== "file" && row.kind !== "worktree" && row.kind !== "dir") return;
        event.preventDefault();
        handlers.onMenu(row, event.clientX, event.clientY);
      }}
    >
      {expandable ? (
        row.open ? <ChevronDown size={11} strokeWidth={1} className="xs" aria-hidden /> : <ChevronRight size={11} strokeWidth={1} className="xs" aria-hidden />
      ) : null}
      {row.kind === "worktree" || row.kind === "repo" ? <GitBranch size={13} strokeWidth={1} className="ic" aria-hidden /> : null}
      {row.kind === "dir" ? (
        row.open ? <FolderOpen size={13} strokeWidth={1} className="ic" aria-hidden /> : <Folder size={13} strokeWidth={1} className="ic" aria-hidden />
      ) : null}
      {row.kind === "file" ? <FileCode2 size={13} strokeWidth={1} className="ic" aria-hidden /> : null}
      {rename ? (
        <FileOpField
          className="x2field-in"
          label={`Rename ${row.label}`}
          initial={rename.initial}
          beforeExtension={rename.beforeExtension}
          scrollEnd
          busy={rename.busy}
          error={rename.error}
          onSubmit={rename.onSubmit}
          onCancel={rename.onCancel}
        />
      ) : (
        <MiddleName text={row.label} middle={row.kind === "file"} />
      )}
      {row.kind === "project" && (row.needs ?? 0) > 0 ? <span className="n amber">{row.needs}</span> : null}
      {row.current && (row.kind === "worktree" || row.kind === "repo") ? (
        <span className="xdot" role="img" aria-label={row.kind === "repo" ? "This thread\u2019s repository" : "Current worktree"} title={row.kind === "repo" ? "This thread\u2019s repository" : "Current worktree"} />
      ) : null}
      {row.badge ? <StatusPill tone={row.badge === "Missing" ? "waiting" : "idle"} label={row.badge} className="x2ro" /> : null}
      {row.kind === "thread" && row.thread ? <ThreadStatus thread={row.thread} /> : null}
      {row.kind === "worktree" && !row.missing ? (
        <NativeButton
          variant="ghost"
          size="sm"
          className="x2more-btn"
          aria-label={`Actions for ${row.label}`}
          aria-haspopup="menu"
          tabIndex={-1}
          icon={<MoreHorizontal size={14} strokeWidth={1.25} aria-hidden />}
          onClick={(event) => {
            event.stopPropagation();
            const rect = event.currentTarget.getBoundingClientRect();
            handlers.onMenu(row, rect.left, rect.bottom + 4);
          }}
        />
      ) : null}
      {row.kind === "file" && row.change ? <ChangeLetter change={row.change} /> : null}
    </div>
  );
});
