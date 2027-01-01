import "./diffPatch.css";
import { ArrowUp, Copy, MessageSquare, SquarePen } from "lucide-react";
import { Fragment, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { useWorkspace } from "../state/workspace";
import { useUi } from "../state/ui";
import { useComposerChips } from "../state/composerChipStore";
import { formatShortcut } from "../shell/shortcuts";
import { charactersOver, chipId, chipLabel, languageForPath, promptWithChips, type ComposerChip, type ReviewChip } from "../composer/composerContext";
import { ConfirmDialog } from "../../ui/Dialog";
import { Button } from "../../ui/controls";
import { diffCommentDraftKey, diffCommentRange, diffSelectionAnchor, gutterNumber, isSelectableDiffRow, markers, numberRows, shownLimit, splitRows, targetEditorLine, updateCommentDraft, type DiffLine, type Row } from "./diffModel";
import type { HunkStaging } from "../../generated/HunkStaging";
import { changedLines, heldReason, hunksOf, type Hunk } from "./hunkModel";
import { PatchHunkHeader, UNSTAGE_EDIT_TIP, type PatchActions } from "./PatchHunkHeader";
import { buildHunkLookup, buildSplitIndex, flushWithRowFocus, ownsPatchFocus, useOneShotFocus, usePatchWindow } from "./patchWindow";

export type { PatchActions };

const count = (value: number) => value.toLocaleString("en-US");

/** A line's text with every find match marked; the current one says so. */
function Text({ text, needle, currentAt }: { text: string; needle: string; currentAt: number | null }) {
  if (needle === "") return <>{text}</>;
  const lower = text.toLowerCase();
  const parts: ReactNode[] = [];
  let from = 0;
  for (let at = lower.indexOf(needle); at >= 0; at = lower.indexOf(needle, from)) {
    if (at > from) parts.push(text.slice(from, at));
    parts.push(
      <mark key={at} className="fhit" aria-current={at === currentAt || undefined}>
        {text.slice(at, at + needle.length)}
      </mark>,
    );
    from = at + needle.length;
  }
  parts.push(text.slice(from));
  return <>{parts}</>;
}

interface Pick { anchor: number; end: number; }

/**
 * A diff comment is a review chip: the composer owns it, and the patch shows it under the line it ends
 * on for as long as the chip exists. Removing either removes both. `origin` ties it to this diff view,
 * as a file comment is tied to the source it was made on.
 */
export function Patch({ lines, path, threadId, origin, needle, current, full, split, onShowAll, actions, staging, narrow, repoId, repoName, reviewComments = true, onGutterLineActivate }: {
  lines: readonly DiffLine[];
  path: string;
  threadId: string;
  origin: string;
  /** The repository the file is in, so a comment made here names it and belongs to that repository's file alone. Set for
   *  another repository of a multi-repository thread; absent for the thread's primary repository, whose file is the thread's
   *  own checkout, and for an ordinary thread. */
  repoId?: string;
  /** That repository's name, said in the comment and in what the engine receives. Set without `repoId` for the thread's
   *  primary repository, which a comment names while it still belongs to the thread's own checkout. */
  repoName?: string;
  /** The lower-cased find text, or "" when nothing is searched. */
  needle: string;
  /** The row and start of the match the find bar is on in this file. */
  current: { row: number; start: number } | null;
  /** Show anyway was pressed: every line is drawn. */
  full: boolean;
  /** The panel is wide enough for Split; below that it stays Unified whatever is chosen. */
  split: boolean;
  onShowAll(): void;
  actions?: PatchActions;
  /** One entry per hunk of the file's patch: how much of it is staged. Absent or short means not known, which keeps a hunk's actions on. */
  staging?: readonly HunkStaging[];
  /** The panel is too narrow for a hunk's buttons: they fold into one More menu. */
  narrow?: boolean;
  /** Enables Chat inline review comments and C / Shift+Arrow selection hotkeys. Default true. */
  reviewComments?: boolean;
  /** Optional gutter line activation callback (e.g. jump to line in Code IDE when reviewComments is false). */
  onGutterLineActivate?: (rowIndex: number, line: number) => void;
}) {
  const storedLayout = useUi((state) => state.diffLayout);
  const layout = split ? storedLayout : "stacked";
  const wrap = useUi((state) => state.diffWrapLines);
  const pushToast = useUi((state) => state.pushToast);
  const cwd = useWorkspace((state) => state.threads[threadId]?.cwd);
  const chips = useComposerChips((state) => state.chips[threadId]);
  const rows = useMemo(() => numberRows(lines), [lines]);
  const shown = useMemo(() => rows.slice(0, shownLimit(rows.length, path, full)), [rows, path, full]);
  const hidden = useMemo(
    () => rows.slice(shown.length).filter((row) => row.line.kind === "add" || row.line.kind === "del").length,
    [rows, shown.length],
  );
  const [pick, setPick] = useState<Pick | null>(null);
  const [cursor, setCursor] = useState<number | null>(null);
  const [focused, setFocused] = useState(false);
  const [drafts, setDrafts] = useState<Readonly<Record<string, string>>>({});
  const [commenting, setCommenting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<Hunk | null>(null);
  const [editing, setEditing] = useState<{ at: number; text: string } | null>(null);
  const [saving, setSaving] = useState(false);
  const dragging = useRef(false);
  const dragged = useRef(false);
  const lastRow = useRef<number | null>(null);
  const hoveredHunk = useRef<number | null>(null);
  const pendingFindRow = useRef<number | null>(null);
  const pendingCursor = useRef<number | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const hintId = useId();
  const hunks = useMemo(() => hunksOf(rows), [rows]);
  const hunkLookup = useMemo(() => buildHunkLookup(rows.length, hunks), [rows.length, hunks]);
  const hunkIndexOf = (at: number) => (at >= 0 && at < hunkLookup.rowToHunk.length ? hunkLookup.rowToHunk[at]! : -1);
  const hunkOf = (at: number): Hunk | undefined => hunks[hunkIndexOf(at)];
  const setHoveredHunk = (next: number | null) => {
    if (hoveredHunk.current === next) return;
    const el = root.current;
    if (el && hoveredHunk.current !== null) {
      el.querySelector(`.pd-hh[data-row="${hoveredHunk.current}"]`)?.removeAttribute("data-hovered");
    }
    hoveredHunk.current = next;
    if (el && next !== null) {
      el.querySelector(`.pd-hh[data-row="${next}"]`)?.setAttribute("data-hovered", "");
    }
  };
  const splitPairs = useMemo(() => (layout === "split" ? splitRows(shown) : []), [layout, shown]);
  const rowToSplit = useMemo(
    () => (layout === "split" ? buildSplitIndex(rows.length, splitPairs) : null),
    [layout, rows.length, splitPairs],
  );
  const itemCount = layout === "split" ? splitPairs.length : shown.length;
  const { measured, start: winStart, end: winEnd, topHeight, bottomHeight, ensureIndexVisible } = usePatchWindow(root, itemCount);
  const itemIndexOfRow = useCallback(
    (rowAt: number) =>
      layout === "split" ? (rowToSplit && rowAt >= 0 && rowAt < rowToSplit.length ? rowToSplit[rowAt]! : -1) : rowAt,
    [layout, rowToSplit],
  );

  useLayoutEffect(() => {
    hoveredHunk.current = null;
  }, [lines]);
  useLayoutEffect(() => {
    const el = root.current;
    if (!el || hoveredHunk.current === null) return;
    el.querySelector(`.pd-hh[data-row="${hoveredHunk.current}"]`)?.setAttribute("data-hovered", "");
  }, [winStart, winEnd, layout]);

  useEffect(() => {
    pendingFindRow.current = current ? current.row : null;
  }, [current]);
  useEffect(() => {
    const target = pendingFindRow.current;
    if (!measured || target === null) return;
    if (ensureIndexVisible(itemIndexOfRow(target))) return;
    root.current?.querySelector(`[data-row="${target}"]`)?.scrollIntoView?.({ block: "nearest" });
    pendingFindRow.current = null;
  }, [measured, current, winStart, winEnd, ensureIndexVisible, itemIndexOfRow]);

  useEffect(() => {
    pendingCursor.current = cursor;
  }, [cursor]);
  useEffect(() => {
    // The arrow keys carry focus with the cursor to that line's button, so a screen reader announces the line.
    const target = pendingCursor.current;
    const element = root.current;
    if (!measured || target === null) return;
    if (!element?.contains(document.activeElement)
      || document.activeElement instanceof HTMLTextAreaElement
      || document.activeElement instanceof HTMLInputElement) {
      pendingCursor.current = null;
      return;
    }
    if (ensureIndexVisible(itemIndexOfRow(target))) return;
    const gut = element.querySelector<HTMLElement>(`[data-row="${target}"] .gut`);
    if (gut) gut.focus();
    else element.focus({ preventScroll: true });
    pendingCursor.current = null;
  }, [measured, cursor, winStart, winEnd, ensureIndexVisible, itemIndexOfRow]);
  useEffect(() => {
    const stop = () => { dragging.current = false; };
    window.addEventListener("pointerup", stop);
    return () => window.removeEventListener("pointerup", stop);
  }, []);

  const sentChips = useComposerChips((state) => state.sent[threadId]);
  // Two repositories can each have changed a file of the same path: the repository is part of what tells a comment's file apart.
  const { sentSet, commentsByEndLine } = useMemo(() => {
    const here = (chip: ComposerChip): chip is ReviewChip => chip.kind === "review" && chip.path === path
      && chip.repoId === repoId && chip.sourceRevision === origin && (chip.sourceCwd ?? "") === (cwd ?? "");
    const pendingList = (chips ?? []).filter(here);
    const sentList = (sentChips ?? []).filter(here);
    const map = new Map<number, ReviewChip[]>();
    for (const chip of [...sentList, ...pendingList]) {
      const endLine = chip.endLine ?? chip.line;
      if (endLine == null) continue;
      const bucket = map.get(endLine);
      if (bucket) bucket.push(chip);
      else map.set(endLine, [chip]);
    }
    return { sentSet: new Set(sentList), commentsByEndLine: map };
  }, [chips, sentChips, path, repoId, origin, cwd]);
  const low = pick ? Math.min(pick.anchor, pick.end) : -1;
  const high = pick ? Math.max(pick.anchor, pick.end) : -1;
  const anchorAt = pick ? diffSelectionAnchor(rows, pick.anchor, pick.end) : null;
  useOneShotFocus(root, commenting && anchorAt !== null ? String(anchorAt) : null, "form.cmt2 textarea", winStart, winEnd);
  useOneShotFocus(root, editing ? String(editing.at) : null, ".pd-ledit input.pd-field", winStart, winEnd);
  const range = pick ? diffCommentRange(rows, pick.anchor, pick.end) : null;
  const draftKey = pick ? diffCommentDraftKey(threadId, origin, cwd, repoId, path, pick.anchor, pick.end, range) : null;
  const text = draftKey ? (drafts[draftKey] ?? "") : "";
  const setText = (next: string) => setDrafts((prev) => updateCommentDraft(prev, draftKey, next));
  const where = range ? `${path} line ${range.line}${range.endLine !== range.line ? `–${range.endLine}` : ""}` : path;
  const heading = range
    ? range.endLine !== range.line ? `Comment on lines ${range.line}–${range.endLine}` : `Comment on line ${range.line}`
    : "Comment";
  const cancel = (restore = true) => flushWithRowFocus(root.current, anchorAt ?? cursor, () => { setPick(null); setText(""); setError(null); setCommenting(false); }, restore);
  const start = (at: number, extend: boolean) => {
    setPick((now) => ({ anchor: extend && now ? now.anchor : at, end: at }));
    setCursor(at);
    setError(null);
    // A click comments on its line; Shift and a drag select first, and the bar under the selection offers Comment.
    setCommenting(!extend);
  };
  const writable = (row: Row | null): row is Row =>
    actions !== undefined &&
    actions.linesEditable !== false &&
    row !== null &&
    row.newNo !== null &&
    (row.line.kind === "add" || row.line.kind === "ctx");
  // A line of a staged hunk is not edited from here either: the hunk's own buttons say why.
  const heldAt = (at: number) => {
    const hi = hunkIndexOf(at);
    return hi >= 0 ? heldReason(staging, hi) : null;
  };
  const editable = (row: Row | null): row is Row => !actions?.stagedScope && writable(row) && heldAt(row.at) === null;
  const stagedLineDisabled = (row: Row | null): boolean => Boolean(actions?.stagedScope && writable(row));
  // A staging update or scope switch to Staged keeps this Patch mounted: close any open line editor or revert dialog.
  const editingHeld = editing !== null && (actions?.stagedScope === true || heldAt(editing.at) !== null);
  const confirmHeld = confirm !== null && (actions?.stagedScope === true || heldAt(confirm.at) !== null);
  useEffect(() => { if (editingHeld) setEditing(null); }, [editingHeld]);
  useEffect(() => { if (confirmHeld) setConfirm(null); }, [confirmHeld]);
  const edit = (row: Row) => { cancel(false); setEditing({ at: row.at, text: row.line.text.slice(1).replace(/\r$/, "") }); };
  const closeEdit = (rowAt: number, restore = true) => flushWithRowFocus(root.current, rowAt, () => setEditing(null), restore);
  const save = async (row: Row) => {
    if (!actions?.saveLine || !editing || saving || row.newNo === null) return;
    if (actions.stagedScope || heldAt(row.at) !== null) { closeEdit(row.at); return; }
    const was = row.line.text.slice(1).replace(/\r$/, "");
    if (editing.text === was) { closeEdit(row.at); return; }
    const hadFocus = ownsPatchFocus(root.current);
    setSaving(true);
    const written = await actions.saveLine(row.newNo, was, editing.text);
    setSaving(false);
    if (written) closeEdit(row.at, hadFocus);
  };
  /** The selected lines go to the composer as one chip; nothing is sent until the person sends the message. */
  const send = () => {
    if (!range) return;
    const have = useComposerChips.getState().chips[threadId] ?? [];
    if (have.some((chip) => chip.kind === "file" && chip.path === path && chip.repoId === repoId && chip.line === range.line && (chip.endLine ?? range.line) === range.endLine)) return;
    const chip: ComposerChip = {
      id: chipId(), kind: "file", path, line: range.line, fromDiff: true, excerpt: range.excerpt, language: languageForPath(path),
      ...(range.endLine !== range.line ? { endLine: range.endLine } : {}),
      ...(repoId === undefined ? {} : { repoId }),
      ...(repoName === undefined ? {} : { repoName }),
    };
    if (charactersOver(promptWithChips(useUi.getState().drafts[threadId] ?? "", [...have, chip]))) {
      setError("This selection would make your message too long. Shorten it before adding it.");
      return;
    }
    useComposerChips.getState().add(threadId, chip);
  };
  const copySelection = () => {
    if (range) void navigator.clipboard?.writeText(range.excerpt).then(() => pushToast("Lines copied"));
  };
  const add = () => {
    if (!range || text.trim() === "") return;
    const chip: ReviewChip = {
      id: chipId(), kind: "review", path, ...range, comment: text.trim(), sourceRevision: origin,
      ...(cwd ? { sourceCwd: cwd } : {}),
      ...(repoId === undefined ? {} : { repoId }),
      ...(repoName === undefined ? {} : { repoName }),
    };
    if (chip.endLine === chip.line) delete chip.endLine;
    const now = useComposerChips.getState().chips[threadId] ?? [];
    if (charactersOver(promptWithChips(useUi.getState().drafts[threadId] ?? "", [...now, chip]))) {
      setError("This comment would make your message too long. Shorten it before adding it.");
      return;
    }
    useComposerChips.getState().add(threadId, chip);
    pushToast("Review comment added to your message");
    cancel();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    // Typing in the comment box or a line being edited keeps its keys.
    const target = event.target as HTMLElement;
    if (target.closest("form, textarea, input")) return;
    // Enter on a button of the selection bar or a hunk header presses that button; only the gutter and the diff itself take it as a command.
    if (event.key === "Enter" && target.closest("button") && !target.classList.contains("gut")) return;
    if (event.key === "Escape" && pick) { event.stopPropagation(); cancel(); return; }
    // Enter on a selection sends it to the engine; on a single line it still opens the comment.
    if (reviewComments && event.key === "Enter" && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
      if (pick && !commenting && range) { event.preventDefault(); send(); return; }
    }
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step) {
      event.preventDefault();
      const at = Math.min(Math.max((cursor ?? (step > 0 ? -1 : shown.length)) + step, 0), shown.length - 1);
      if (reviewComments && event.shiftKey && isSelectableDiffRow(shown[at])) {
        const origin = cursor !== null && isSelectableDiffRow(shown[cursor]) ? cursor : at;
        setPick((now) => ({ anchor: now?.anchor ?? origin, end: at }));
        setCursor(at);
        setError(null);
        setCommenting(false);
      } else setCursor(at);
    } else if (reviewComments && (event.key === "c" || event.key === "C") && !event.metaKey && !event.ctrlKey && !event.altKey && cursor !== null && shown[cursor]?.newNo != null) {
      event.preventDefault();
      start(cursor, false);
    }
  };

  const gutter = (row: Row, side: "old" | "new") => {
    const number = side === "old" ? row.oldNo : row.newNo;
    if (!reviewComments) {
      if (!onGutterLineActivate || number === null) return <i>{number}</i>;
      const lineNo = targetEditorLine(rows, row.at);
      return (
        <button
          type="button"
          className="gut gut-jump"
          tabIndex={cursor === row.at ? 0 : -1}
          aria-label={`Jump to line ${lineNo}`}
          onClick={() => onGutterLineActivate(row.at, lineNo)}
        >
          <span className="gn">{number}</span>
        </button>
      );
    }
    const commentable = side === "new" && row.newNo !== null;
    if (!commentable) return <i>{number}</i>;
    return (
      <button
        type="button"
        className="gut"
        tabIndex={cursor === row.at ? 0 : -1}
        aria-label={`Comment on line ${row.newNo}`}
        aria-pressed={pick !== null && row.at >= low && row.at <= high}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          if (event.shiftKey) { dragged.current = false; return; }
          dragging.current = true;
          dragged.current = false;
          setPick({ anchor: row.at, end: row.at });
          setCursor(row.at);
          setError(null);
          setCommenting(false);
        }}
        onClick={(event) => {
          if (dragged.current) { dragged.current = false; return; }
          start(row.at, event.shiftKey);
        }}
      >
        <span className="gn">{number}</span>
        <span className="gp" aria-hidden>+</span>
      </button>
    );
  };

  const cell = (row: Row | null, side: "old" | "new", split: boolean) => {
    if (!row) return <div className="l ghost-cell" aria-hidden />;
    const kind = row.line.kind;
    const selected = pick !== null && row.at >= low && row.at <= high;
    const mark = markers[kind];
    const body = row.line.text.slice(1);
    if (editing?.at === row.at && side === "new") {
      return (
        <div className="pd-ledit" data-row={row.at}>
          <i>{row.newNo}</i>
          <b aria-hidden>{kind === "add" ? "+" : ""}</b>
          <input
            className="pd-field"
            aria-label={`Edit line ${row.newNo}`}
            value={editing.text}
            spellCheck={false}
            onChange={(event) => setEditing({ at: row.at, text: event.target.value })}
            onKeyDown={(event) => {
              if (event.key === "Escape") { event.stopPropagation(); closeEdit(row.at); }
              else if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) { event.preventDefault(); void save(row); }
            }}
          />
        </div>
      );
    }
    return (
      <div
        className={`l ${kind === "add" ? "add" : kind === "del" ? "del" : ""} ${selected ? "lsel" : ""} ${cursor === row.at && focused ? "hov" : ""}`}
        data-row={row.at}
        onDoubleClick={editable(row) && side === "new" ? () => edit(row) : undefined}
        onPointerEnter={() => {
          lastRow.current = row.at;
          const hunk = hunkOf(row.at);
          if (hunk) setHoveredHunk(hunk.at);
          if (!dragging.current || !isSelectableDiffRow(row)) return;
          dragged.current = true;
          setPick((now) => (now ? { ...now, end: row.at } : now));
        }}
      >
        {split || side === "new" || (!reviewComments && onGutterLineActivate) ? gutter(row, side) : <i>{gutterNumber(row)}</i>}
        <b aria-hidden>{kind === "add" ? "+" : kind === "del" ? "−" : ""}</b>
        <code>
          {mark ? <span className="sr-only">{mark}: </span> : null}
          <Text text={body || " "} needle={needle} currentAt={current?.row === row.at ? current.start : null} />
        </code>
        {editable(row) && side === "new" ? (
          <button type="button" className="pd-hb ic1 pd-pen" tabIndex={cursor === row.at ? 0 : -1} aria-label={`Edit line ${row.newNo}`} title={`Edit line ${row.newNo}`} onClick={() => edit(row)}>
            <SquarePen size={12} aria-hidden />
          </button>
        ) : stagedLineDisabled(row) && side === "new" ? (
          <button type="button" className="pd-hb ic1 pd-pen" tabIndex={cursor === row.at ? 0 : -1} disabled aria-label={`Edit line ${row.newNo}`} title={UNSTAGE_EDIT_TIP} aria-description={UNSTAGE_EDIT_TIP}>
            <SquarePen size={12} aria-hidden />
          </button>
        ) : null}
      </div>
    );
  };

  /** The line Edit a line takes: the one the keyboard is on or the pointer last touched in this hunk, else its first added line. */
  const editTarget = (hunk: Hunk) => {
    const inHunk = (at: number | null) => (at === null ? undefined : hunk.rows.find((row) => row.at === at && writable(row)));
    return inHunk(focused ? cursor : null) ?? inHunk(lastRow.current) ?? hunk.rows.find((row) => row.line.kind === "add" && writable(row));
  };
  const hunkHeader = (row: Row) => {
    const hi = hunkLookup.headerToHunk.get(row.at);
    return (
      <PatchHunkHeader
        key={row.at}
        row={row}
        hunk={hi !== undefined ? hunks[hi] : undefined}
        hunkIndex={hi}
        active={focused && cursor !== null && hunkOf(cursor)?.at === row.at}
        actions={actions}
        staging={staging}
        narrow={narrow}
        resolveEditTarget={editTarget}
        onEdit={edit}
        onConfirmRevert={setConfirm}
        onCopyToast={() => pushToast("Hunk copied")}
        onPointerEnter={() => setHoveredHunk(row.at)}
      />
    );
  };

  const unifiedCell = (row: Row) => {
    const kind = row.line.kind;
    if (kind === "hunk") return hunkHeader(row);
    if (kind === "meta") return <div key={row.at} className="hh2" data-row={row.at}>{row.line.text}</div>;
    // A removed line numbers on the old side; the rest on the new side, where a comment can be made.
    return cell(row, kind === "del" ? "old" : "new", false);
  };

  const after = (row: Row | null) => {
    if (!row || row.newNo === null) return null;
    const under = reviewComments ? (commentsByEndLine.get(row.newNo) ?? []) : [];
    const form = reviewComments && pick !== null && commenting && row.at === anchorAt;
    const bar = reviewComments && pick !== null && !commenting && row.at === anchorAt;
    const editBar = editing?.at === row.at ? row : null;
    if (under.length === 0 && !form && !bar && !editBar) return null;
    return (
      <>
        {editBar ? (
          <div className="pd-ebar">
            Esc cancels · {formatShortcut("mod+↵")} saves to the file
            <span className="end">
              <Button small tone="quiet" onClick={() => closeEdit(editBar.at)}>Cancel</Button>
              <Button small tone="primary" disabled={saving} onClick={() => void save(editBar)}>Save line</Button>
            </span>
          </div>
        ) : null}
        {bar ? (
          range ? (
            <div className="pd-sbar" role="toolbar" aria-label="Selection">
              <button type="button" onClick={() => setCommenting(true)}><MessageSquare size={13} aria-hidden />Comment</button>
              <button type="button" className="on" onClick={send}><ArrowUp size={13} aria-hidden />Send selection to engine</button>
              <button type="button" aria-label="Copy" title="Copy" onClick={copySelection}><Copy size={13} aria-hidden /></button>
            </div>
          ) : (
            <p role="alert" className="t3 pd-sbar-note">Select at most 4,000 characters of the diff for a comment.</p>
          )
        ) : null}
        {bar && error ? <p role="alert" className="t3 pd-sbar-note">{error}</p> : null}
        {under.map((chip) => (
          <div key={chip.id} className="cmt2" role="note" aria-label={`Review comment ${chipLabel(chip)}`}>
            <span>
              <b>You</b> · {chip.comment} <span className="t3">{sentSet.has(chip) ? "Sent to the agent" : "Sent with your next message"}</span>
            </span>
            {sentSet.has(chip) ? null : (
              <div className="row">
                <Button small tone="quiet" onClick={() => flushWithRowFocus(root.current, row.at, () => useComposerChips.getState().remove(threadId, chip.id))}>
                  Remove comment
                </Button>
              </div>
            )}
          </div>
        ))}
        {form ? (
          <form
            className="cmt2"
            onSubmit={(event) => { event.preventDefault(); add(); }}
            onKeyDown={(event) => {
              if (event.key === "Escape") { event.stopPropagation(); cancel(); }
              else if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) { event.preventDefault(); add(); }
            }}
          >
            <label htmlFor={`diff-comment-${path}`} className="t3">{heading}</label>
            <textarea
              id={`diff-comment-${path}`}
              className="ta"
              aria-label={`Review comment on ${where}`}
              value={text}
              maxLength={20000}
              onChange={(event) => setText(event.target.value)}
            />
            {!range ? <p role="alert" className="t3">Select at most 4,000 characters of the diff for a comment.</p> : null}
            {error ? <p role="alert" className="t3">{error}</p> : null}
            <div className="row">
              <span className="t3 grow">Sent with your next message</span>
              <Button small tone="quiet" onClick={() => cancel()}>Cancel</Button>
              <Button small tone="primary" type="submit" disabled={!range || text.trim() === ""}>Comment</Button>
            </div>
          </form>
        ) : null}
      </>
    );
  };

  const body = layout === "split"
    ? splitPairs.slice(winStart, winEnd).map((pair, offset) => {
        const at = winStart + offset;
        return (
          <Fragment key={at}>
            {pair.left && (pair.left.line.kind === "hunk" || pair.left.line.kind === "meta") ? (
              unifiedCell(pair.left)
            ) : (
              <div className="sp2">
                {cell(pair.left, "old", true)}
                {cell(pair.right, "new", true)}
              </div>
            )}
            {after(pair.right)}
          </Fragment>
        );
      })
    : shown.slice(winStart, winEnd).map((row) => <Fragment key={row.at}>{unifiedCell(row)}{after(row)}</Fragment>);
  const hasGutterJump = Boolean(onGutterLineActivate) && shown.some((row) => row.line.kind !== "hunk" && row.line.kind !== "meta" && (row.oldNo !== null || row.newNo !== null));
  return (
    <>
      <div
        ref={root}
        className="d2"
        tabIndex={0}
        role="group"
        aria-label="Patch"
        data-layout={layout}
        data-wrap={wrap ? "on" : "off"}
        onKeyDown={onKeyDown}
        onPointerLeave={() => setHoveredHunk(null)}
        aria-describedby={hintId}
        onFocus={() => setFocused(true)}
        onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false); }}
      >
        {topHeight > 0 ? <div data-spacer="top" aria-hidden="true" style={{ height: topHeight, flex: "none" }} /> : null}
        {body}
        {bottomHeight > 0 ? <div data-spacer="bottom" aria-hidden="true" style={{ height: bottomHeight, flex: "none" }} /> : null}
      </div>
      {confirm && actions?.revert && !confirmHeld ? (
        <ConfirmDialog
          title="Revert this hunk?"
          confirmLabel="Revert hunk"
          tone="danger"
          cancelFocus
          onClose={() => setConfirm(null)}
          onConfirm={() => actions.revert!(confirm)}
        >
          <p>
            {changedLines(confirm)} of {path} {changedLines(confirm).startsWith("Lines") ? "go" : "goes"} back to the last commit. You can undo it for 10 seconds afterwards.
          </p>
        </ConfirmDialog>
      ) : null}
      <span id={hintId} className="sr-only">
        {reviewComments ? "Arrow keys move between lines, C comments on the line, Shift and an arrow extend the range." : hasGutterJump ? "Arrow keys move between lines, Enter or Space on a line number jumps to that line." : "Arrow keys move between lines."}
      </span>
      {rows.length > shown.length ? (
        <div className="x2banner">
          <span>Large diff: {count(hidden)} lines not shown.</span>
          <span className="sp" />
          <Button small tone="quiet" onClick={onShowAll}>Show anyway</Button>
        </div>
      ) : null}
    </>
  );
}
