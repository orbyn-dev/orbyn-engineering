import { ChevronRight, FileCode2, Minus, Plus, Undo2 } from "lucide-react";
import type { FileDiff } from "../../../../generated/FileDiff";
import { IconButton } from "../../../../ui/controls";
import { FileTypeIcon } from "../../../content";
import { nameOf } from "../../session/codeSession";
import { canDiscardWorktreeFile, vcsBadgeFor, type DiffScope } from "./sourceControlApi";
import "./sourceControl.css";

function parentDirOf(path: string): string {
  const idx = path.lastIndexOf("/");
  return idx > 0 ? path.slice(0, idx) : "";
}

export interface ChangeSectionProps {
  scope: DiffScope;
  title: string;
  files: readonly FileDiff[];
  collapsed: boolean;
  onToggleCollapse(): void;
  activeDiffPath: string | null;
  activeDiffScope: DiffScope;
  canMutate: boolean;
  disabledReason?: string;
  onSelectFile(file: FileDiff, scope: DiffScope): void;
  onOpenFile(path: string): void;
  onToggleStageFile(file: FileDiff, staged: boolean): void;
  onToggleStageAll(staged: boolean): void;
  onRequestDiscard?(file: FileDiff): void;
}

export function ChangeSection({
  scope,
  title,
  files,
  collapsed,
  onToggleCollapse,
  activeDiffPath,
  activeDiffScope,
  canMutate,
  disabledReason,
  onSelectFile,
  onOpenFile,
  onToggleStageFile,
  onToggleStageAll,
  onRequestDiscard,
}: ChangeSectionProps) {
  const isWorktree = scope === "worktree";

  return (
    <section className="ide-scm-section" aria-label={title}>
      <div className="ide-scm-section-head">
        <button
          type="button"
          className="ide-scm-section-toggle"
          aria-expanded={!collapsed}
          onClick={onToggleCollapse}
        >
          <ChevronRight
            size={13}
            className="ide-scm-section-chev"
            data-open={!collapsed ? "true" : undefined}
            aria-hidden="true"
          />
          <span className="ide-scm-section-title">{title}</span>
          <span className="ide-scm-section-count">{files.length}</span>
        </button>

        {files.length > 0 && (
          <div className="ide-scm-section-actions">
            <IconButton
              label={isWorktree ? "Stage all changes" : "Unstage all changes"}
              title={disabledReason ?? (isWorktree ? "Stage all changes" : "Unstage all changes")}
              disabled={!canMutate}
              onClick={() => onToggleStageAll(isWorktree)}
            >
              {isWorktree ? <Plus size={14} aria-hidden /> : <Minus size={14} aria-hidden />}
            </IconButton>
          </div>
        )}
      </div>

      {!collapsed && files.length > 0 && (
        <div className="ide-scm-file-list" role="list">
          {files.map((file) => {
            const badge = vcsBadgeFor(file, isWorktree);
            const dir = parentDirOf(file.path);
            const isCurrent = activeDiffPath === file.path && activeDiffScope === scope;
            const discardable = isWorktree && canDiscardWorktreeFile(file);

            return (
              <div
                key={file.path}
                className="code-match ide-scm-file-item"
                role="listitem"
                data-current={isCurrent ? "true" : undefined}
              >
                <button
                  type="button"
                  className="code-row ide-scm-file-row"
                  data-current={isCurrent ? "true" : undefined}
                  data-change={badge.kind}
                  title={file.path}
                  onClick={() => onSelectFile(file, scope)}
                >
                  <FileTypeIcon path={file.path} size={14} className="ide-scm-file-icon" />
                  <span className="ide-scm-file-label">
                    <span className="ide-scm-file-name">{nameOf(file.path)}</span>
                    {dir && <span className="ide-scm-file-dir">{dir}</span>}
                  </span>
                  <span className="ide-scm-badge" data-vcs={badge.kind} title={badge.title}>
                    {badge.code}
                  </span>
                </button>

                <div className="ide-scm-row-actions">
                  {file.status !== "deleted" && (
                    <IconButton
                      label={"Open " + file.path}
                      title={"Open " + file.path}
                      onClick={() => onOpenFile(file.path)}
                    >
                      <FileCode2 size={13} aria-hidden />
                    </IconButton>
                  )}

                  {isWorktree && onRequestDiscard && (
                    <IconButton
                      label={"Discard " + file.path}
                      title={
                        disabledReason
                        ?? (!discardable
                          ? "Discard is unavailable for binary or conflicted files; use the terminal."
                          : `Discard changes in ${file.path}`)
                      }
                      disabled={!canMutate || !discardable}
                      onClick={() => onRequestDiscard(file)}
                    >
                      <Undo2 size={13} aria-hidden />
                    </IconButton>
                  )}

                  <IconButton
                    label={(isWorktree ? "Stage " : "Unstage ") + file.path}
                    title={disabledReason ?? ((isWorktree ? "Stage " : "Unstage ") + file.path)}
                    disabled={!canMutate}
                    onClick={() => onToggleStageFile(file, isWorktree)}
                  >
                    {isWorktree ? <Plus size={14} aria-hidden /> : <Minus size={14} aria-hidden />}
                  </IconButton>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
