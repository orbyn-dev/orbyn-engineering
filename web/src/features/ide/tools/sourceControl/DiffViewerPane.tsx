import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { Minus, Plus, Undo2, WrapText, X } from "lucide-react";
import { canSendPersonKey } from "../../../../api/personKey";
import type { FileDiff } from "../../../../generated/FileDiff";
import { useUi } from "../../../../product/state/ui";
import { Button, IconButton } from "../../../../ui/controls";
import { Segmented } from "../../../../ui/Segmented";
import { FileTypeIcon } from "../../../content";
import {
  DiffPatch,
  isBinaryPatch,
  numberRows,
  singleHunkPatch,
  type Hunk,
  type PatchActions,
} from "../../../panels";
import { errorText, type CodeSession } from "../../session/codeSession";
import { formatByteSize } from "./conflictDiff";
import {
  extractHeaderMeta,
  LARGE_DIFF_BYTES,
  LARGE_DIFF_LINES,
  measurePatch,
  parseDiffLinesSafe,
  previewSlice,
  targetEditorLine,
  useDiffSyntaxHighlights,
} from "./diffViewerHelpers";
import {
  revertWorktreeHunk,
  sourceControlApi,
  undoRevertedHunk,
  vcsBadgeFor,
  type DiffScope,
} from "./sourceControlApi";
import "./sourceControl.css";
import "./diffAndConflict.css";

export { LARGE_DIFF_BYTES, LARGE_DIFF_LINES, parseDiffLinesSafe };

const UNDO_MS = 10_000;

export interface DiffViewerPaneProps {
  session: CodeSession;
  diff: FileDiff;
  diffScope: DiffScope;
  /** Non-null when the same file also has changes in the opposite scope (partial staging). */
  otherScopeAvailable: boolean;
  threadId?: string;
  locked: boolean;
  browserReadOnly: boolean;
  /** Shared busy state coordinated across SourceControlTool and DiffViewerPane. */
  sharedBusy?: boolean;
  /** Exclusive lock wrapper preventing concurrent mutations across sidebar and diff viewer. */
  runExclusive?<T>(task: () => Promise<T>): Promise<T | undefined>;
  /** True when the file no longer has changes after an in-place mutation. */
  cleanNotice?: boolean;
  onSelectScope(scope: DiffScope): void;
  onAfterMutation(path: string, preferredScope: DiffScope): Promise<void>;
  onJumpToLine(path: string, line: number): void;
  onOpenFile(path: string): void;
  onClose(): void;
}

export function DiffViewerPane({
  session,
  diff,
  diffScope,
  otherScopeAvailable,
  threadId,
  locked,
  browserReadOnly,
  sharedBusy = false,
  runExclusive,
  cleanNotice = false,
  onSelectScope,
  onAfterMutation,
  onJumpToLine,
  onOpenFile,
  onClose,
}: DiffViewerPaneProps) {
  const diffLayout = useUi((state) => state.diffLayout);
  const diffWrapLines = useUi((state) => state.diffWrapLines);
  const setPrefs = useUi((state) => state.setPrefs);

  // A refresh can replace a patch at the same path. Guard the first render of the replacement, too.
  const [expanded, setExpanded] = useState<{ session: CodeSession; scope: DiffScope; diff: FileDiff } | null>(null);
  const loadFull = expanded?.session === session && expanded.scope === diffScope
    && expanded.diff.path === diff.path && expanded.diff.repo_id === diff.repo_id && expanded.diff.patch === diff.patch;
  const showFull = () => setExpanded({ session, scope: diffScope, diff });
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState("");
  const [undoEntry, setUndoEntry] = useState<{ path: string; before: string; revision: string } | null>(null);
  const [paneWidth, setPaneWidth] = useState(0);
  const paneRef = useRef<HTMLDivElement>(null);
  const patchHostRef = useRef<HTMLDivElement>(null);
  const undoTimerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(() => () => clearTimeout(undoTimerRef.current), []);

  useEffect(() => {
    if (expanded && !loadFull) setExpanded(null);
  }, [expanded, loadFull]);

  useEffect(() => {
    setActionError("");
  }, [diff.path, diffScope]);

  // Keep the 10-second Undo banner alive if diffScope flips (e.g. worktree -> staged on partial staging).
  useEffect(() => {
    clearTimeout(undoTimerRef.current);
    setUndoEntry(null);
  }, [diff.path]);

  useEffect(() => {
    const el = paneRef.current;
    if (!el) return;
    const measure = () => setPaneWidth(el.clientWidth);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const stats = useMemo(() => measurePatch(diff.patch), [diff.patch]);
  const isLargeDiff = stats.bytes > LARGE_DIFF_BYTES || stats.exceedsLines;
  const truncated = isLargeDiff && !loadFull;
  const effectivePatch = useMemo(
    () => (truncated ? previewSlice(diff.patch) : diff.patch),
    [diff.patch, truncated],
  );

  const binary = useMemo(() => isBinaryPatch(diff.patch), [diff.patch]);
  const headerMeta = useMemo(() => extractHeaderMeta(diff.patch), [diff.patch]);
  const lines = useMemo(
    () => (binary ? [] : parseDiffLinesSafe(effectivePatch)),
    [binary, effectivePatch],
  );
  const rows = useMemo(() => numberRows(lines), [lines]);
  const badge = useMemo(() => vcsBadgeFor(diff, diffScope === "worktree"), [diff, diffScope]);

  useDiffSyntaxHighlights(patchHostRef, diff.path, binary, rows, [diffLayout, diffWrapLines, loadFull]);

  const anyBusy = busy || sharedBusy;
  const canMutate = !locked && !browserReadOnly && !anyBusy && canSendPersonKey();
  const stageDisabledReason = browserReadOnly
    ? "Staging requires the Orbyn desktop app."
    : locked
      ? "This checkout is read-only."
      : undefined;

  const execMutating = useCallback(
    async (task: () => Promise<void>) => {
      const wrapped = async () => {
        setBusy(true);
        setActionError("");
        try {
          await task();
        } catch (failure) {
          setActionError(errorText(failure));
        } finally {
          setBusy(false);
        }
      };
      if (runExclusive) await runExclusive(wrapped);
      else await wrapped();
    },
    [runExclusive],
  );

  async function toggleFileStage() {
    if (!canMutate || !canSendPersonKey()) return;
    const nextStaged = diffScope === "worktree";
    await execMutating(async () => {
      await session.api.stage({ path: diff.path, staged: nextStaged });
      await onAfterMutation(diff.path, nextStaged ? "staged" : "worktree");
    });
  }

  const handleUnstageHunk = useCallback(
    async (hunk: Hunk) => {
      if (truncated || !threadId || locked || browserReadOnly || !canSendPersonKey()) return;
      await execMutating(async () => {
        await sourceControlApi.unstageHunk(threadId, {
          path: diff.path,
          patch: singleHunkPatch(diff.patch, hunk),
          ...(session.root.repoId ? { repo_id: session.root.repoId } : {}),
        });
        await onAfterMutation(diff.path, "staged");
      });
    },
    [truncated, threadId, locked, browserReadOnly, execMutating, diff.path, diff.patch, session.root.repoId, onAfterMutation],
  );

  const handleRevertHunk = useCallback(
    async (hunk: Hunk) => {
      if (truncated || locked || browserReadOnly || !canSendPersonKey()) return;
      await execMutating(async () => {
        const reverted = await revertWorktreeHunk(session, diff.path, hunk);
        clearTimeout(undoTimerRef.current);
        setUndoEntry({ path: diff.path, before: reverted.before, revision: reverted.revision });
        undoTimerRef.current = setTimeout(() => setUndoEntry(null), UNDO_MS);
        await onAfterMutation(diff.path, "worktree");
      });
    },
    [truncated, locked, browserReadOnly, execMutating, session, diff.path, onAfterMutation],
  );

  const handleUndoRevert = async () => {
    if (!undoEntry || !canMutate || !canSendPersonKey()) return;
    const snapshot = undoEntry;
    clearTimeout(undoTimerRef.current);
    setUndoEntry(null);
    await execMutating(async () => {
      await undoRevertedHunk(session, snapshot.path, snapshot.before, snapshot.revision);
      await onAfterMutation(snapshot.path, "worktree");
    });
  };

  const patchActions: PatchActions | undefined = useMemo(() => {
    // Never allow hunk-level mutations on a truncated preview patch.
    if (truncated || binary || diff.status === "conflicted" || cleanNotice) return undefined;
    if (diffScope === "staged") {
      const canUnstageHunk = Boolean(threadId) && !locked && !browserReadOnly && !anyBusy;
      return {
        revertible: false,
        stagedScope: true,
        linesEditable: false,
        unstage: canUnstageHunk ? handleUnstageHunk : undefined,
        unstageDisabledTip: !canUnstageHunk
          ? stageDisabledReason ?? "Unstaging individual hunks requires an active session on this checkout; use Unstage file above."
          : undefined,
      };
    }
    const canRevertHere =
      !locked
      && !browserReadOnly
      && !anyBusy
      && diff.status !== "added"
      && diff.status !== "untracked"
      && diff.status !== "copied"
      && diff.status !== "deleted";
    if (!canRevertHere) return undefined;
    return {
      revertible: true,
      stagedScope: false,
      linesEditable: false,
      revert: handleRevertHunk,
    };
  }, [
    truncated,
    binary,
    diff.status,
    cleanNotice,
    diffScope,
    threadId,
    locked,
    browserReadOnly,
    anyBusy,
    handleUnstageHunk,
    handleRevertHunk,
    stageDisabledReason,
  ]);

  const findGutterRow = (target: EventTarget | null): number | null => {
    if (diff.status === "deleted" || !(target instanceof Element)) return null;
    const gutter = target.closest(".gut, .l > i");
    if (!gutter) return null;
    const rowEl = gutter.closest<HTMLElement>(".l[data-row]");
    if (!rowEl || rowEl.dataset.row === undefined) return null;
    const index = Number(rowEl.dataset.row);
    return Number.isFinite(index) ? index : null;
  };

  const onHostPointerDownCapture = (event: PointerEvent<HTMLDivElement>) => {
    if (findGutterRow(event.target) !== null) {
      event.preventDefault();
      event.stopPropagation();
    }
  };

  const onHostClickCapture = (event: MouseEvent<HTMLDivElement>) => {
    const rowIndex = findGutterRow(event.target);
    if (rowIndex === null) return;
    event.preventDefault();
    event.stopPropagation();
    onJumpToLine(diff.path, targetEditorLine(rows, rowIndex));
  };

  const onHostKeyDownCapture = (event: KeyboardEvent<HTMLDivElement>) => {
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest("input, textarea")) return;

    // Suppress DiffPatch's Chat review-comment hotkeys (C / Shift+Arrow) in IDE mode.
    if (
      !event.metaKey
      && !event.ctrlKey
      && !event.altKey
      && (event.key === "c" || event.key === "C" || (event.shiftKey && (event.key === "ArrowUp" || event.key === "ArrowDown")))
    ) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }

    if (event.key !== "Enter" && event.key !== " ") return;
    const rowIndex = findGutterRow(event.target);
    if (rowIndex === null) return;
    event.preventDefault();
    event.stopPropagation();
    onJumpToLine(diff.path, targetEditorLine(rows, rowIndex));
  };

  const splitAllowed = paneWidth === 0 || paneWidth >= 560;
  const showHeaderStrip = Boolean(
    headerMeta.renameFrom || headerMeta.modeNote || (headerMeta.fromFile && headerMeta.toFile),
  );

  return (
    <div className="code-column ide-diff-pane" ref={paneRef} data-diff-scope={diffScope}>
      <div className="ide-diff-header">
        <div className="ide-diff-identity">
          <FileTypeIcon path={diff.path} size={14} className="ide-diff-file-icon" />
          <span className="ide-diff-path" title={diff.path}>{diff.path}</span>
          <span className="ide-scm-badge" data-vcs={badge.kind} title={badge.title}>
            {badge.code}
          </span>
          {!binary && (
            <span className="ide-diff-stats" aria-label={`${diff.additions} additions, ${diff.deletions} deletions`}>
              <span className="ide-diff-stat-add">+{diff.additions}</span>
              <span className="ide-diff-stat-del">−{diff.deletions}</span>
            </span>
          )}
        </div>

        <div className="ide-diff-controls">
          {otherScopeAvailable ? (
            <Segmented
              label="Diff scope"
              value={diffScope}
              options={[
                { value: "worktree", label: "Changes" },
                { value: "staged", label: "Staged" },
              ]}
              onChange={onSelectScope}
            />
          ) : (
            <span className="ide-diff-scope-pill">
              {diffScope === "staged" ? "Staged" : "Working tree"}
            </span>
          )}

          <Segmented
            label="Diff layout"
            value={diffLayout}
            options={[
              { value: "stacked", label: "Unified" },
              { value: "split", label: "Split", disabled: !splitAllowed, why: "Widen the window for split diff" },
            ]}
            onChange={(next) => setPrefs({ diffLayout: next })}
          />

          <IconButton
            label="Toggle wrap lines"
            pressed={diffWrapLines}
            onClick={() => setPrefs({ diffWrapLines: !diffWrapLines })}
          >
            <WrapText size={14} aria-hidden />
          </IconButton>

          {!cleanNotice && (
            <Button
              small
              tone="secondary"
              busy={busy}
              disabled={!canMutate}
              title={stageDisabledReason ?? (diffScope === "worktree" ? `Stage ${diff.path}` : `Unstage ${diff.path}`)}
              icon={diffScope === "worktree" ? <Plus size={13} aria-hidden /> : <Minus size={13} aria-hidden />}
              onClick={() => void toggleFileStage()}
            >
              {diffScope === "worktree" ? "Stage file" : "Unstage file"}
            </Button>
          )}

          {diff.status !== "deleted" && (
            <Button small tone="quiet" onClick={() => onOpenFile(diff.path)}>
              Open file
            </Button>
          )}

          <IconButton label="Close diff" onClick={onClose}>
            <X size={14} aria-hidden />
          </IconButton>
        </div>
      </div>

      {actionError && (
        <div className="ide-diff-banner" data-tone="error" role="alert">
          <span>{actionError}</span>
          <IconButton label="Dismiss diff error" onClick={() => setActionError("")}>
            <X size={13} aria-hidden />
          </IconButton>
        </div>
      )}

      {undoEntry && (
        <div className="ide-diff-banner" data-tone="info" role="status">
          <span>Reverted a hunk in {undoEntry.path}.</span>
          <div className="ide-diff-banner-actions">
            <Button small tone="secondary" icon={<Undo2 size={12} aria-hidden />} disabled={!canMutate} onClick={() => void handleUndoRevert()}>
              Undo revert
            </Button>
            <IconButton label="Dismiss undo" onClick={() => { clearTimeout(undoTimerRef.current); setUndoEntry(null); }}>
              <X size={13} aria-hidden />
            </IconButton>
          </div>
        </div>
      )}

      {cleanNotice && (
        <div className="ide-diff-banner" data-tone="info" role="status">
          <span>No remaining changes for {diff.path}.</span>
          {diff.status !== "deleted" && (
            <Button small tone="quiet" onClick={() => onOpenFile(diff.path)}>
              Open file
            </Button>
          )}
        </div>
      )}

      {truncated && (
        <div className="ide-diff-banner" data-tone="warn" role="status">
          <span>
            Large diff ({formatByteSize(stats.bytes)}
            {stats.exceedsLines ? `, >${LARGE_DIFF_LINES.toLocaleString("en-US")} lines` : `, ${stats.lines.toLocaleString("en-US")} lines`}) — showing preview. Load full diff to inspect all lines or revert/unstage individual hunks.
          </span>
          <Button small tone="quiet" onClick={showFull}>
            Load full diff
          </Button>
        </div>
      )}

      {showHeaderStrip && !cleanNotice && (
        <div className="ide-diff-meta-strip">
          {headerMeta.renameFrom && (
            <span>
              Renamed from <code>{headerMeta.renameFrom}</code>
              {headerMeta.similarity !== null && headerMeta.similarity !== undefined ? ` (${headerMeta.similarity}%)` : ""}
            </span>
          )}
          {headerMeta.modeNote && <span>{headerMeta.modeNote}</span>}
          {headerMeta.fromFile && headerMeta.toFile && (
            <span className="ide-diff-meta-files">
              <span>{headerMeta.fromFile}</span>
              <span aria-hidden="true">→</span>
              <span>{headerMeta.toFile}</span>
            </span>
          )}
        </div>
      )}

      <div className="ide-diff-scroll">
        {cleanNotice ? (
          <div className="ide-diff-empty">
            <p>All changes in {diff.path} have been cleared.</p>
          </div>
        ) : binary ? (
          <div className="ide-diff-empty">
            <p>Binary file changed — text diff unavailable.</p>
            {diff.status !== "deleted" && (
              <Button small onClick={() => onOpenFile(diff.path)}>Open file</Button>
            )}
          </div>
        ) : lines.length === 0 ? (
          <div className="ide-diff-empty">
            <p>{headerMeta.renameFrom ? "Renamed with no line changes." : "No text changes to display."}</p>
          </div>
        ) : (
          <div
            ref={patchHostRef}
            className="ide-diff-patch-host"
            data-jumpable={diff.status !== "deleted" ? "true" : undefined}
            onPointerDownCapture={onHostPointerDownCapture}
            onClickCapture={onHostClickCapture}
            onKeyDownCapture={onHostKeyDownCapture}
          >
            <DiffPatch
              lines={lines}
              path={diff.path}
              threadId={threadId ?? ""}
              origin={`ide:${session.root.worktreeId}:${diffScope}`}
              needle=""
              current={null}
              full={loadFull}
              split={splitAllowed}
              onShowAll={showFull}
              actions={patchActions}
              staging={diffScope === "worktree" ? diff.hunk_staging : undefined}
              narrow={paneWidth > 0 && paneWidth < 460}
              repoId={session.root.repoId}
            />
          </div>
        )}
      </div>
    </div>
  );
}
