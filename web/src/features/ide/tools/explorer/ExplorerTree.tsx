import { useEffect, useRef, useState } from "react";
import { useStore } from "zustand";
import { ChevronRight, Folder, FolderOpen } from "lucide-react";
import type { ExplorerTree as ExplorerTreeData } from "../../../../generated/ExplorerTree";
import { Button } from "../../../../ui/controls";
import { FileTypeIcon } from "../../../content";
import { cappedLabel, ChangeLetter, EXPLORER_PAGE, MiddleName } from "../../../workspace";
import { errorText, nameOf, type CodeSession } from "../../session/codeSession";
import type { useExplorerDrag } from "../useExplorerDrag";
import type { useExplorerMenu } from "../useExplorerMenu";
import type { OpenFile } from "../useExplorerOpen";
import { InlineEntryInput } from "./InlineEntryInput";
import "./ideExplorer.css";

export interface InlineTreeOp {
  action: "create_file" | "create_directory" | "move";
  /** Folder where a new file/folder is being created, or parent folder of renamed entry. */
  parentFolder: string;
  /** Existing path being renamed when action === "move". */
  targetPath: string;
  directory: boolean;
}

export interface ExplorerTreeProps {
  session: CodeSession;
  reveal(): void;
  openFile: OpenFile;
  drag: ReturnType<typeof useExplorerDrag>;
  menu: ReturnType<typeof useExplorerMenu>;
  folder: string;
  level: number;
  selected: string;
  rootFilter?: string;
  hardRefresh: number;
  softRefresh: number;
  onRootReadOnly?(readOnly: boolean): void;
  inlineOp: InlineTreeOp | null;
  inlineBusy: boolean;
  inlineError: string;
  onClearInlineError(): void;
  onCommitInline(value: string, restoreFocus?: boolean): Promise<boolean>;
  onCancelInline(restoreFocus?: boolean): void;
  select(path: string, directory: boolean): void;
}

export function ExplorerTree({
  session,
  reveal,
  openFile,
  drag,
  menu,
  folder,
  level,
  selected,
  rootFilter = "",
  hardRefresh,
  softRefresh,
  onRootReadOnly,
  inlineOp,
  inlineBusy,
  inlineError,
  onClearInlineError,
  onCommitInline,
  onCancelInline,
  select,
}: ExplorerTreeProps) {
  const [tree, setTree] = useState<(ExplorerTreeData & { version: number })>();
  const [failure, setFailure] = useState("");
  const [localFilter, setLocalFilter] = useState("");
  const [limit, setLimit] = useState(EXPLORER_PAGE);
  const [retryCount, setRetryCount] = useState(0);
  const expanded = useStore(session.store, (s) => s.expanded);
  const version = useStore(session.store, (s) => s.version);
  const active = useStore(session.store, (s) => s.active);
  const filter = level === 0 ? rootFilter : localFilter;

  const appliedHard = useRef(hardRefresh);
  const appliedVersion = useRef(version);
  const appliedRetry = useRef(retryCount);

  useEffect(() => {
    const abort = new AbortController();
    const forceRefresh =
      appliedHard.current !== hardRefresh
      || appliedVersion.current !== version
      || appliedRetry.current !== retryCount;
    void session.api.tree(folder, abort.signal, filter, forceRefresh).then((value) => {
      if (!abort.signal.aborted) {
        // Commit refresh markers only on settled loads so React StrictMode abort+remount keeps refresh=true.
        appliedHard.current = hardRefresh;
        appliedVersion.current = version;
        appliedRetry.current = retryCount;
        if (level === 0) onRootReadOnly?.(Boolean(value.read_only));
        setTree({ ...value, version });
        setFailure("");
      }
    }).catch((error) => {
      if (!abort.signal.aborted) setFailure(errorText(error));
    });
    return () => abort.abort();
  }, [session, folder, level, version, filter, hardRefresh, softRefresh, retryCount, onRootReadOnly]);

  useEffect(() => {
    setLimit(EXPLORER_PAGE);
  }, [filter]);

  const showCreateHere = Boolean(
    inlineOp &&
    (inlineOp.action === "create_file" || inlineOp.action === "create_directory") &&
    inlineOp.parentFolder === folder,
  );

  if (failure) {
    return (
      <div className="code-tree-error" role="alert">
        <p>{failure}</p>
        <Button small onClick={() => setRetryCount((n) => n + 1)}>Retry</Button>
      </div>
    );
  }
  if (!tree) return <p role="status">Loading files…</p>;

  const createLabel = inlineOp?.action === "create_directory" ? "New folder name" : "New file name";
  const createPlaceholder = inlineOp?.action === "create_directory" ? "folder-name" : "file-name.ts";

  return (
    <>
      {level > 0 && (tree.truncated || localFilter) && (
        <input
          aria-label={`Filter ${folder}`}
          className="code-input code-tree-subfilter"
          placeholder={`Filter ${nameOf(folder)}…`}
          value={localFilter}
          onChange={(e) => { setLocalFilter(e.target.value); setLimit(EXPLORER_PAGE); }}
        />
      )}
      {showCreateHere && inlineOp && (
        <InlineEntryInput
          key={`${inlineOp.action}:${inlineOp.parentFolder}`}
          kind={inlineOp.action}
          directory={inlineOp.action === "create_directory"}
          initialValue=""
          level={level}
          busy={inlineBusy}
          error={inlineError}
          label={createLabel}
          placeholder={createPlaceholder}
          onClearError={onClearInlineError}
          onCommit={onCommitInline}
          onCancel={onCancelInline}
        />
      )}
      {tree.entries.length === 0 && !showCreateHere && <p className="code-muted">No files here</p>}
      {tree.entries.slice(0, limit).map((entry) => {
        const dir = entry.kind === "directory";
        const unavailable = entry.kind === "symlink" || entry.change === "deleted";
        const open = expanded.includes(entry.path);
        const isCurrent = entry.path === (drag.hover ?? (selected || active));
        const isDropTarget = dir && drag.hover === entry.path;
        const isRenaming = Boolean(inlineOp && inlineOp.action === "move" && inlineOp.targetPath === entry.path);
        const FolderGlyph = open ? FolderOpen : Folder;

        return (
          <div
            key={entry.path}
            className="code-tree-item"
            role="treeitem"
            aria-level={level + 1}
            aria-expanded={dir ? open : undefined}
            aria-selected={isCurrent}
          >
            {isRenaming ? (
              <InlineEntryInput
                key={`rename:${entry.path}`}
                kind="move"
                directory={dir}
                initialValue={entry.name}
                selectStem={!dir}
                level={level}
                busy={inlineBusy}
                error={inlineError}
                label={`Rename ${entry.name}`}
                placeholder={entry.name}
                onClearError={onClearInlineError}
                onCommit={onCommitInline}
                onCancel={onCancelInline}
              />
            ) : (
              <button
                type="button"
                className="code-row"
                style={{ paddingInlineStart: 10 + level * 14 }}
                data-change={entry.change ?? undefined}
                data-current={isCurrent}
                data-drop-target={isDropTarget ? "true" : undefined}
                data-readonly={tree.read_only ? "true" : undefined}
                title={entry.path}
                aria-expanded={dir ? open : undefined}
                disabled={unavailable}
                {...(!unavailable ? menu.entryMenu(entry.path, dir, tree.read_only) : {})}
                {...drag.row(entry.path, dir, unavailable || tree.read_only || tree.version !== version)}
                onDoubleClick={(e) => { if (!dir) openFile(entry.path, e.currentTarget, true); }}
                onClick={(e) => {
                  select(entry.path, dir);
                  if (dir) {
                    session.store.setState({
                      expanded: open ? expanded.filter((item) => item !== entry.path) : [...expanded, entry.path],
                    });
                  } else {
                    openFile(entry.path, e.currentTarget);
                    reveal();
                  }
                }}
              >
                {level > 0 && (
                  <span className="code-tree-guides" aria-hidden="true">
                    {Array.from({ length: level }, (_, idx) => (
                      <span key={idx} className="code-tree-guide" style={{ insetInlineStart: 16 + idx * 14 }} />
                    ))}
                  </span>
                )}
                {dir ? (
                  <ChevronRight
                    size={13}
                    className="code-tree-chev"
                    data-open={open ? "true" : undefined}
                    aria-hidden="true"
                  />
                ) : (
                  <span className="code-tree-chev-spacer" aria-hidden="true" />
                )}
                {dir ? (
                  <FolderGlyph size={14} className="code-tree-icon" aria-hidden="true" />
                ) : (
                  <FileTypeIcon path={entry.path} size={14} className="code-tree-icon" />
                )}
                <MiddleName text={entry.name} middle />
                {entry.change && <ChangeLetter change={entry.change} />}
              </button>
            )}
            {dir && open && (
              <div role="group">
                <ExplorerTree
                  session={session}
                  reveal={reveal}
                  openFile={openFile}
                  drag={drag}
                  menu={menu}
                  folder={entry.path}
                  level={level + 1}
                  selected={selected}
                  hardRefresh={hardRefresh}
                  softRefresh={softRefresh}
                  inlineOp={inlineOp}
                  inlineBusy={inlineBusy}
                  inlineError={inlineError}
                  onClearInlineError={onClearInlineError}
                  onCommitInline={onCommitInline}
                  onCancelInline={onCancelInline}
                  select={select}
                />
              </div>
            )}
          </div>
        );
      })}
      {tree.entries.length > limit
        ? <Button small tone="quiet" onClick={() => setLimit(limit + EXPLORER_PAGE)}>Show {tree.entries.length - limit} more</Button>
        : tree.truncated && <p role="status">{cappedLabel(tree)}</p>}
    </>
  );
}
