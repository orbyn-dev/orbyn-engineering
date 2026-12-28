import { useEffect, useMemo, useRef, useState } from "react";
import { Check, Copy, AlertTriangle } from "lucide-react";
import { canSendPersonKey } from "../../../../api/personKey";
import type { FileContent } from "../../../../api/types";
import { Dialog } from "../../../../ui/Dialog";
import { Button } from "../../../../ui/controls";
import { Segmented } from "../../../../ui/Segmented";
import type { CodeSession, Document } from "../../session/codeSession";
import {
  computeConflictDiff,
  CONFLICT_MAX_EXPANDED_BYTES,
  CONFLICT_MAX_EXPANDED_LINES,
  CONFLICT_PREVIEW_BYTES,
  CONFLICT_PREVIEW_LINES,
  formatByteSize,
  MAX_LINE_DISPLAY_CHARS,
} from "./conflictDiff";
import "./diffAndConflict.css";

const PAGE_SIZE = 250;

export interface ConflictResolverPaneProps {
  session: CodeSession;
  current: Document;
  conflict: FileContent;
  locked: boolean;
  browserReadOnly: boolean;
  onClose(): void;
}

export function ConflictResolverPane({
  session,
  current,
  conflict,
  locked,
  browserReadOnly,
  onClose,
}: ConflictResolverPaneProps) {
  const [expanded, setExpanded] = useState(false);
  const [filter, setFilter] = useState<"all" | "changes">("all");
  const [visibleLimit, setVisibleLimit] = useState(PAGE_SIZE);
  const [copyState, setCopyState] = useState<"idle" | "copied" | "error">("idle");
  const [saveError, setSaveError] = useState("");
  const copyTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const rowsRef = useRef<HTMLDivElement>(null);
  const pendingFocus = useRef<"expand" | "more" | null>(null);

  useEffect(() => () => clearTimeout(copyTimer.current), []);

  useEffect(() => {
    setExpanded(false);
    setFilter("all");
    setVisibleLimit(PAGE_SIZE);
    setCopyState("idle");
    setSaveError("");
  }, [current.file.path, conflict.revision]);

  const diff = useMemo(
    () =>
      computeConflictDiff(current.text, conflict.content, {
        maxBytes: expanded ? CONFLICT_MAX_EXPANDED_BYTES : CONFLICT_PREVIEW_BYTES,
        maxLines: expanded ? CONFLICT_MAX_EXPANDED_LINES : CONFLICT_PREVIEW_LINES,
      }),
    [current.text, conflict.content, expanded],
  );

  const filteredRows = useMemo(
    () => (filter === "changes" ? diff.rows.filter((row) => row.kind !== "equal") : diff.rows),
    [diff.rows, filter],
  );
  const shownRows = useMemo(() => filteredRows.slice(0, visibleLimit), [filteredRows, visibleLimit]);
  const remainingRows = Math.max(0, filteredRows.length - shownRows.length);
  const hasClampedDiff = useMemo(() => diff.rows.some((row) => row.differsBeyondClamp), [diff.rows]);

  useEffect(() => {
    const kind = pendingFocus.current;
    if (!kind) return;
    pendingFocus.current = null;
    if (kind === "expand" && diff.truncated && diff.canExpand) return;
    if (kind === "more" && remainingRows > 0) return;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      rowsRef.current?.focus({ preventScroll: true });
    }
  }, [expanded, visibleLimit, remainingRows, diff.truncated, diff.canExpand]);

  const cannotOverwrite = locked || browserReadOnly || current.file.read_only || conflict.read_only || conflict.binary;
  const overwriteBlockedReason = browserReadOnly
    ? "Overwriting disk is disabled in the browser — open the Orbyn desktop app to save."
    : conflict.binary
      ? "The version on disk is now binary and cannot be overwritten from this text draft."
      : locked || current.file.read_only || conflict.read_only
        ? "This file or checkout is read-only, so your draft cannot overwrite disk right now."
        : null;

  const handleUseDisk = () => {
    session.update(current.file.path, {
      text: conflict.content,
      file: conflict,
      conflict: undefined,
      conflictKind: undefined,
      recoveryBase: undefined,
    });
    onClose();
  };

  const handleKeepDraft = async () => {
    if (cannotOverwrite || !canSendPersonKey()) return;
    setSaveError("");
    const saved = await session.save(current.file.path, conflict.revision);
    if (saved) {
      onClose();
      return;
    }
    const latest = session.find(current.file.path);
    const sessionErr = session.store.getState().error;
    if (latest?.conflict && latest.conflict.revision !== conflict.revision) {
      setSaveError("The file changed on disk again. Review the updated disk version before saving.");
    } else if (latest?.conflictKind === "deleted_on_disk") {
      setSaveError("The file was deleted on disk. Close compare to save it as a new file.");
    } else if (sessionErr) {
      setSaveError(sessionErr);
    } else {
      setSaveError("Could not overwrite disk. Review the latest state and try again.");
    }
  };

  async function copyDraft() {
    clearTimeout(copyTimer.current);
    try {
      if (!navigator.clipboard?.writeText) throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(current.text);
      setCopyState("copied");
      copyTimer.current = setTimeout(() => setCopyState("idle"), 1800);
    } catch {
      setCopyState("error");
    }
  }

  return (
    <Dialog
      title={"Compare " + current.file.path}
      className="ide-conflict-dialog"
      busy={current.saving}
      onClose={onClose}
      footer={(
        <div className="ide-conflict-footer">
          <div className="ide-conflict-footer-left">
            <Button disabled={current.saving} onClick={onClose}>
              Close compare
            </Button>
            <Button
              disabled={current.saving}
              icon={copyState === "copied" ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />}
              onClick={() => void copyDraft()}
            >
              {copyState === "copied" ? "Copied draft" : "Copy my draft"}
            </Button>
            {copyState === "error" && (
              <span className="ide-conflict-copy-err" role="alert">Clipboard unavailable</span>
            )}
          </div>
          <div className="ide-conflict-footer-right">
            <Button
              disabled={current.saving}
              title="Discard your unsaved draft and reload the disk version"
              onClick={handleUseDisk}
            >
              Use disk version
            </Button>
            <Button
              tone="primary"
              busy={current.saving}
              disabled={cannotOverwrite}
              title={overwriteBlockedReason ?? "Keep your unsaved draft and overwrite the file on disk"}
              onClick={() => void handleKeepDraft()}
            >
              Save my version
            </Button>
          </div>
        </div>
      )}
    >
      <div className="ide-conflict-shell">
        <div className="ide-conflict-toolbar">
          <div className="ide-conflict-stats" aria-live="polite">
            <span className="ide-conflict-stat">
              {diff.changedHunks} {diff.changedHunks === 1 ? "hunk" : "hunks"}
            </span>
            {diff.modifiedLines > 0 && (
              <span className="ide-conflict-stat ide-conflict-stat-mod">~{diff.modifiedLines} modified</span>
            )}
            {diff.removedLines > 0 && (
              <span className="ide-conflict-stat ide-conflict-stat-draft">+{diff.removedLines} draft only</span>
            )}
            {diff.addedLines > 0 && (
              <span className="ide-conflict-stat ide-conflict-stat-disk">+{diff.addedLines} disk only</span>
            )}
            {diff.lineEndingDiff && (
              <span className="ide-conflict-stat ide-conflict-stat-mod">
                EOL: {diff.lineEndingDiff.draftEol} vs {diff.lineEndingDiff.diskEol}
              </span>
            )}
          </div>
          <Segmented
            label="Conflict line filter"
            value={filter}
            options={[
              { value: "all", label: "All lines" },
              { value: "changes", label: "Only changes" },
            ]}
            onChange={(next) => {
              setFilter(next);
              setVisibleLimit(PAGE_SIZE);
            }}
          />
        </div>

        {saveError && (
          <div className="ide-conflict-banner" data-tone="error" role="alert">
            <AlertTriangle size={14} aria-hidden />
            <span>{saveError}</span>
          </div>
        )}

        {overwriteBlockedReason && (
          <div className="ide-conflict-banner" data-tone="warn" role="status">
            <AlertTriangle size={14} aria-hidden />
            <span>{overwriteBlockedReason}</span>
          </div>
        )}

        {diff.lineEndingDiff && (
          <div className="ide-conflict-banner" data-tone="info" role="status">
            <span>
              {diff.lineEndingDiff.onlyDifference
                ? `Only line endings differ (Your draft: ${diff.lineEndingDiff.draftEol} vs On disk: ${diff.lineEndingDiff.diskEol}).`
                : `Line endings also differ (Your draft: ${diff.lineEndingDiff.draftEol} vs On disk: ${diff.lineEndingDiff.diskEol}).`}
            </span>
          </div>
        )}

        {hasClampedDiff && (
          <div className="ide-conflict-banner" data-tone="info" role="status">
            <span>
              One or more long lines differ after character {MAX_LINE_DISPLAY_CHARS.toLocaleString("en-US")}.
            </span>
          </div>
        )}

        {diff.truncated && (
          <div className="ide-conflict-banner" data-tone="info" role="status">
            <span>
              Large file conflict ({formatByteSize(diff.draftBytes)} draft vs {formatByteSize(diff.diskBytes)} on disk) — showing bounded preview ({Math.max(diff.shownDraftLines, diff.shownDiskLines).toLocaleString("en-US")} lines) to keep the UI responsive.
              {diff.differsBeyondPreview ? " Changes begin after the preview window." : ""}
            </span>
            {diff.canExpand && (
              <Button small tone="quiet" onClick={() => { pendingFocus.current = "expand"; setExpanded(true); }}>
                Load more preview
              </Button>
            )}
          </div>
        )}

        {conflict.binary ? (
          <div className="ide-conflict-empty" role="status">
            The file on disk is binary ({formatByteSize(conflict.size)}). Copy your draft or reload from disk.
          </div>
        ) : (
          <div className="ide-conflict-table" role="region" aria-label="Side-by-side conflict comparison">
            <div className="ide-conflict-head">
              <div className="ide-conflict-col-head">
                <strong>Your unsaved draft</strong>
                <span>{formatByteSize(diff.draftBytes)}</span>
              </div>
              <div className="ide-conflict-col-head">
                <strong>On disk</strong>
                <span>{formatByteSize(diff.diskBytes)}</span>
              </div>
            </div>

            <div className="ide-conflict-rows" ref={rowsRef} tabIndex={-1}>
              {shownRows.length === 0 ? (
                <div className="ide-conflict-empty">
                  {filter === "changes"
                    ? diff.lineEndingDiff?.onlyDifference
                      ? `No text differences — only line endings differ (${diff.lineEndingDiff.draftEol} vs ${diff.lineEndingDiff.diskEol}).`
                      : diff.differsBeyondPreview
                        ? "No differences inside the bounded preview window; differences occur later in the file."
                        : "No line differences in the preview."
                    : "Both versions are empty."}
                </div>
              ) : (
                shownRows.map((row, index) => (
                  <div key={index} className="ide-conflict-row" data-kind={row.kind}>
                    <div
                      className="ide-conflict-cell ide-conflict-cell-draft"
                      data-side-state={
                        row.draftText === null ? "empty" : row.kind === "removed" ? "draft-only" : row.kind
                      }
                    >
                      <span className="ide-conflict-ln" aria-hidden="true">{row.draftLineNo ?? ""}</span>
                      <code className="ide-conflict-code">{row.draftText ?? " "}</code>
                    </div>
                    <div
                      className="ide-conflict-cell ide-conflict-cell-disk"
                      data-side-state={
                        row.diskText === null ? "empty" : row.kind === "added" ? "disk-only" : row.kind
                      }
                    >
                      <span className="ide-conflict-ln" aria-hidden="true">{row.diskLineNo ?? ""}</span>
                      <code className="ide-conflict-code">{row.diskText ?? " "}</code>
                    </div>
                  </div>
                ))
              )}

              {remainingRows > 0 && (
                <div className="ide-conflict-more">
                  <span>{remainingRows.toLocaleString("en-US")} more preview rows hidden.</span>
                  <Button small tone="quiet" onClick={() => { pendingFocus.current = "more"; setVisibleLimit((limit) => limit + PAGE_SIZE); }}>
                    Show next {Math.min(PAGE_SIZE, remainingRows)} rows
                  </Button>
                </div>
              )}
            </div>
          </div>
        )}
      </div>
    </Dialog>
  );
}
