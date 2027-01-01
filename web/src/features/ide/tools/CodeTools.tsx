import { useCallback, useEffect, useRef, useState } from "react";
import { useStore } from "zustand";
import { FilePlus2, Folder, FolderPlus, Pencil, RotateCw, Trash2 } from "lucide-react";
import { canSendPersonKey } from "../../../api/personKey";
import type { ExplorerFileAction } from "../../../generated/ExplorerFileAction";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import type { FileDiff } from "../../../generated/FileDiff";
import type { SearchHit } from "../../../generated/SearchHit";
import { AWAKE, useRefreshOn } from "../../../lib/dataRefresh";
import { Dialog } from "../../../ui/Dialog";
import { Button, IconButton } from "../../../ui/controls";
import { dirty, errorText, hasConflict, parentDirOf as parentOf, type CodeSession, type Document } from "../session/codeSession";
import { ExplorerTree, type InlineTreeOp } from "./explorer/ExplorerTree";
import { remapRenamedPaths } from "./explorer/explorerRename";
import { moveTreeFocus } from "./moveTreeFocus";
import { SearchPanel } from "./search/SearchPanel";
import type { DiffScope } from "./sourceControl/sourceControlApi";
import { useExplorerDrag } from "./useExplorerDrag";
import { useExplorerMenu } from "./useExplorerMenu";
import type { OpenFile } from "./useExplorerOpen";
import type { FileHandoff } from "./useFileHandoff";

export type ToolProps = {
  openFile?: OpenFile;
  files?: FileHandoff;
  session: CodeSession;
  locked: boolean;
  reveal(): void;
  refreshCheckout?(): void;
  cwd?: string;
  searchFocusTick?: number;
  row?: ExplorerWorktree;
  git?: boolean;
  agentLocked?: boolean;
  browserReadOnly?: boolean;
  diffScope?: DiffScope;
  sharedBusy?: boolean;
  runExclusive?<T>(task: () => Promise<T>): Promise<T | undefined>;
  onOpenDiff?(file: FileDiff, scope: DiffScope): void;
  onDiffListsLoaded?(
    staged: FileDiff[],
    worktree: FileDiff[],
    hint?: { path: string; preferredScope: DiffScope },
  ): void;
};

type Action = ExplorerFileAction["action"];

const actions = [
  ["create_file", "New file", FilePlus2],
  ["create_directory", "New folder", FolderPlus],
  ["move", "Rename or move", Pencil],
  ["delete", "Delete", Trash2],
] as const;

function ancestorChain(folder: string): string[] {
  if (!folder) return [];
  const parts = folder.split("/").filter(Boolean);
  return parts.map((_, idx) => parts.slice(0, idx + 1).join("/"));
}

function validateRelativePath(raw: string): string | null {
  if (!raw || raw.includes("\0")) return "Enter a valid file or folder name.";
  if (raw.includes("\\")) return "Backslashes are not allowed in names.";
  if (raw.startsWith("/") || raw.endsWith("/")) return "Names cannot start or end with '/'.";
  const segments = raw.split("/");
  if (segments.some((seg) => !seg || seg === "." || seg === "..")) {
    return "Path segments cannot be empty, '.', or '..'.";
  }
  return null;
}

function findRowByTitle(root: ParentNode | null, targetPath: string): HTMLElement | null {
  if (!root || !targetPath) return null;
  const rows = root.querySelectorAll<HTMLElement>(".code-row[title]");
  return Array.from(rows).find((row) => row.getAttribute("title") === targetPath) ?? null;
}

function hasProtectedDestination(docs: readonly Document[], sourcePath: string, destination: string): boolean {
  return docs.some((doc) => {
    const docPath = doc.file.path;
    if (docPath === sourcePath || docPath.startsWith(sourcePath + "/")) return false;
    const collides = docPath === destination || docPath.startsWith(destination + "/");
    return collides && (dirty(doc) || Boolean(doc.saving) || hasConflict(doc));
  });
}

export function ExplorerTool({
  files,
  session,
  locked,
  reveal,
  refreshCheckout,
  cwd,
  openFile = (path, _, pin) => void session.open(path, pin),
}: ToolProps) {
  const [path, setPath] = useState("");
  const [directory, setDirectory] = useState(false);
  const [rootFilter, setRootFilter] = useState("");
  const [inlineOp, setInlineOp] = useState<InlineTreeOp | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<{ path: string; directory: boolean } | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [blocked, setBlocked] = useState("");
  const [rootReadOnly, setRootReadOnly] = useState(false);
  const [hardRefresh, setHardRefresh] = useState(0);
  const [softRefresh, setSoftRefresh] = useState(0);

  const headingRef = useRef<HTMLDivElement>(null);
  const rootRowRef = useRef<HTMLButtonElement>(null);
  const treeRootRef = useRef<HTMLDivElement>(null);
  const inlineReturnRef = useRef<{ path: string; trigger: HTMLElement | null } | null>(null);
  const focusRafRef = useRef<number | null>(null);

  useEffect(() => {
    setRootReadOnly(false);
  }, [session]);

  useEffect(
    () => () => {
      if (focusRafRef.current !== null) cancelAnimationFrame(focusRafRef.current);
    },
    [],
  );

  const restoreExplorerFocus = useCallback((preferredPath?: string) => {
    const ret = inlineReturnRef.current;
    inlineReturnRef.current = null;
    if (focusRafRef.current !== null) cancelAnimationFrame(focusRafRef.current);
    focusRafRef.current = requestAnimationFrame(() => {
      focusRafRef.current = null;
      const active = document.activeElement;
      if (
        active &&
        active !== document.body &&
        active !== document.documentElement &&
        active.isConnected
      ) {
        return;
      }
      const target =
        findRowByTitle(treeRootRef.current, preferredPath ?? "") ??
        findRowByTitle(treeRootRef.current, ret?.path ?? "") ??
        (ret?.trigger?.isConnected ? ret.trigger : null) ??
        rootRowRef.current;
      target?.focus();
    });
  }, []);

  // Live FS/VCS refresh: real explorer invalidations force refresh=1; window focus (AWAKE) does a calm cached read.
  useRefreshOn(
    (what) => what === `explorer:${session.root.projectId}` || what === "explorer",
    () => setHardRefresh((n) => n + 1),
  );
  useRefreshOn(
    (what) => what === AWAKE,
    () => setSoftRefresh((n) => n + 1),
  );

  const effectivelyLocked = locked || rootReadOnly;

  const select = (value: string, dir: boolean) => {
    if (!busy) {
      setPath(value);
      setDirectory(dir);
    }
  };

  // A saved edit still belongs to its path while the initial disk read is pending.
  const documents = () => [...session.store.getState().docs, ...session.restoringDrafts()];

  function startInlineCreate(kind: "create_file" | "create_directory", folder: string, trigger?: HTMLElement | null) {
    if (effectivelyLocked || busy || !canSendPersonKey()) return;
    setError("");
    setDeleteTarget(null);
    inlineReturnRef.current = { path: folder, trigger: trigger ?? null };
    if (folder) {
      const chain = ancestorChain(folder);
      session.store.setState((s) => ({ expanded: [...new Set([...s.expanded, ...chain])] }));
    }
    setInlineOp({ action: kind, parentFolder: folder, targetPath: "", directory: kind === "create_directory" });
  }

  function startInlineRename(targetPath: string, isDir: boolean, trigger?: HTMLElement | null) {
    if (effectivelyLocked || busy || !targetPath || !canSendPersonKey()) return;
    setError("");
    setDeleteTarget(null);
    inlineReturnRef.current = { path: targetPath, trigger: trigger ?? null };
    const parentFolder = parentOf(targetPath);
    if (parentFolder) {
      const chain = ancestorChain(parentFolder);
      session.store.setState((s) => ({ expanded: [...new Set([...s.expanded, ...chain])] }));
    }
    setPath(targetPath);
    setDirectory(isDir);
    setInlineOp({ action: "move", parentFolder, targetPath, directory: isDir });
  }

  async function startDelete(targetPath: string, isDir: boolean) {
    if (effectivelyLocked || busy || !targetPath || !canSendPersonKey()) return;
    setError("");
    setInlineOp(null);
    setPath(targetPath);
    setDirectory(isDir);
    if (isDir && !documents().some((doc) => doc.file.path.startsWith(targetPath + "/") && (dirty(doc) || doc.saving))) {
      setBusy(true);
      try {
        const tree = await session.api.tree(targetPath, undefined, "", true);
        const present = tree.entries.filter((entry) => entry.change !== "deleted").length;
        if (present || tree.truncated) {
          const n = tree.truncated ? tree.total : present;
          setBlocked(`It holds ${tree.total_at_least ? "at least " : ""}${n} item${n === 1 ? "" : "s"}. Only empty folders can be deleted.`);
          return;
        }
      } catch (failure) {
        setError(errorText(failure));
        return;
      } finally {
        setBusy(false);
      }
    }
    setDeleteTarget({ path: targetPath, directory: isDir });
  }

  function beginToolbarAction(id: Action) {
    const parent = directory ? path : parentOf(path);
    const title = actions.find(([actionId]) => actionId === id)?.[1];
    const trigger = title
      ? headingRef.current?.querySelector<HTMLElement>(`button[aria-label="${title}"]`) ?? null
      : null;
    if (id === "create_file" || id === "create_directory") {
      startInlineCreate(id, parent, trigger);
    } else if (id === "move") {
      startInlineRename(path, directory, trigger);
    } else if (id === "delete") {
      void startDelete(path, directory);
    }
  }

  async function apply(
    action: Action,
    targetPath: string,
    destination: string,
    isDir: boolean,
    fromDrag = false,
    restoreFocus = false,
  ): Promise<boolean> {
    if (effectivelyLocked || busy || !canSendPersonKey()) {
      setError("This checkout is read-only.");
      return false;
    }
    const affected = documents().filter(
      (doc) => doc.file.path === targetPath || doc.file.path.startsWith(targetPath + "/"),
    );
    if ((action === "move" || action === "delete") && affected.some((doc) => dirty(doc) || doc.saving)) {
      setError("Save or close the edited files first.");
      return false;
    }
    if (action === "move" && affected.some((doc) => doc.file.read_only)) {
      setError("This file is read-only. Refresh files to check again.");
      return false;
    }
    if (action === "move" && hasProtectedDestination(documents(), targetPath, destination)) {
      setError("Save or discard edited files at the destination first, or choose another name.");
      return false;
    }
    setError("");
    setBusy(true);
    try {
      const request: ExplorerFileAction = action === "move"
        ? { action, path: targetPath, destination }
        : { action, path: action === "delete" ? targetPath : destination };
      await session.api.fileAction(request);

      if (action === "delete") {
        for (const doc of affected) {
          const live = session.find(doc.file.path) ?? doc;
          if (!live.saving && !dirty(live)) session.close(doc.file.path, false);
        }
      } else if (action === "move") {
        const lateCollision = hasProtectedDestination(documents(), targetPath, destination);
        const remapped = remapRenamedPaths(session, targetPath, destination, isDir);
        const retainedSource = session.store.getState().docs.some(
          (doc) => doc.file.path === targetPath || (isDir && doc.file.path.startsWith(targetPath + "/")),
        );
        const keptDestination = lateCollision || retainedSource;
        if (keptDestination) {
          setError("Moved on disk, but kept unsaved destination edits in their existing tab.");
        }
        if (!isDir && !remapped && !keptDestination) {
          void session.open(destination, true);
          reveal();
        } else if (!isDir && remapped && !fromDrag) {
          reveal();
        }
      } else if (action === "create_file") {
        void session.open(destination, true);
        reveal();
      } else if (action === "create_directory") {
        const chain = ancestorChain(parentOf(destination));
        if (chain.length > 0) {
          session.store.setState((s) => ({ expanded: [...new Set([...s.expanded, ...chain])] }));
        }
      }

      session.refresh();
      select("", false);
      setInlineOp(null);
      setDeleteTarget(null);
      if ((action === "create_directory" || action === "move") && restoreFocus) {
        restoreExplorerFocus(destination);
      } else {
        inlineReturnRef.current = null;
      }
      return true;
    } catch (failure) {
      setError(errorText(failure));
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function commitInline(rawValue: string, restoreFocus = true): Promise<boolean> {
    if (!inlineOp) return false;
    const trimmed = rawValue.trim();
    const invalidInput = validateRelativePath(trimmed);
    if (invalidInput) {
      setError(invalidInput);
      return false;
    }
    if (inlineOp.action === "move") {
      const destination = trimmed.includes("/")
        ? trimmed
        : inlineOp.parentFolder
          ? `${inlineOp.parentFolder}/${trimmed}`
          : trimmed;
      const invalidDest = validateRelativePath(destination);
      if (invalidDest) {
        setError(invalidDest);
        return false;
      }
      if (destination === inlineOp.targetPath) {
        const unchangedPath = inlineOp.targetPath;
        setInlineOp(null);
        setError("");
        if (restoreFocus) restoreExplorerFocus(unchangedPath);
        else inlineReturnRef.current = null;
        return true;
      }
      return apply("move", inlineOp.targetPath, destination, inlineOp.directory, false, restoreFocus);
    }
    const destination = inlineOp.parentFolder ? `${inlineOp.parentFolder}/${trimmed}` : trimmed;
    const invalidDest = validateRelativePath(destination);
    if (invalidDest) {
      setError(invalidDest);
      return false;
    }
    return apply(inlineOp.action, "", destination, inlineOp.action === "create_directory", false, restoreFocus);
  }

  function cancelInline(restoreFocus = true) {
    const preferred = inlineOp?.action === "move" ? inlineOp.targetPath : inlineOp?.parentFolder;
    setInlineOp(null);
    setError("");
    if (restoreFocus) restoreExplorerFocus(preferred);
    else inlineReturnRef.current = null;
  }

  const menu = useExplorerMenu(
    session,
    effectivelyLocked,
    busy,
    {
      onNewFile: (folder) => startInlineCreate("create_file", folder),
      onNewFolder: (folder) => startInlineCreate("create_directory", folder),
      onRename: (entryPath, isDir) => startInlineRename(entryPath, isDir),
      onDelete: (entryPath, isDir) => { void startDelete(entryPath, isDir); },
    },
    files,
    cwd,
  );

  const drag = useExplorerDrag(
    session,
    effectivelyLocked || busy || Boolean(inlineOp) || Boolean(deleteTarget) || Boolean(blocked),
    (move) => { void apply("move", move.path, move.destination, move.directory, true); },
    files,
  );

  const handleExplicitRefresh = () => {
    if (refreshCheckout) refreshCheckout();
    else session.refresh();
  };

  return (
    <>
      <div className="code-heading" ref={headingRef}>
        <h3>Explorer</h3>
        {actions.map(([id, title, Icon]) => (
          <IconButton
            key={id}
            label={title}
            disabled={effectivelyLocked || busy || (!path && (id === "delete" || id === "move"))}
            onClick={() => beginToolbarAction(id)}
          >
            <Icon size={14} />
          </IconButton>
        ))}
        <IconButton label="Refresh files" onClick={handleExplicitRefresh}>
          <RotateCw size={14} />
        </IconButton>
      </div>
      <div className="code-tree-filter">
        <input
          aria-label="Filter this folder"
          className="code-input"
          placeholder="Filter files…"
          value={rootFilter}
          onChange={(e) => setRootFilter(e.target.value)}
        />
      </div>
      <button
        ref={rootRowRef}
        type="button"
        className="code-row"
        data-current={drag.hover === ""}
        data-drop-target={drag.hover === "" ? "true" : undefined}
        {...menu.entryMenu("", true, effectivelyLocked)}
        {...drag.row("", true)}
        onClick={() => select("", false)}
      >
        <Folder size={14} aria-hidden="true" />
        Checkout root
      </button>
      {!inlineOp && !deleteTarget && error && <p role="alert">{error}</p>}
      <div
        ref={treeRootRef}
        role="tree"
        className="code-tree-root"
        aria-label="Checkout files"
        onKeyDown={(e) => moveTreeFocus(e, (entryPath, isDir) => startInlineRename(entryPath, isDir))}
      >
        <ExplorerTree
          session={session}
          openFile={openFile}
          reveal={reveal}
          drag={drag}
          menu={menu}
          folder=""
          level={0}
          selected={path}
          rootFilter={rootFilter}
          hardRefresh={hardRefresh}
          softRefresh={softRefresh}
          onRootReadOnly={setRootReadOnly}
          inlineOp={inlineOp}
          inlineBusy={busy}
          inlineError={error}
          onClearInlineError={() => setError("")}
          onCommitInline={commitInline}
          onCancelInline={cancelInline}
          select={select}
        />
      </div>
      {menu.popup}
      {blocked && (
        <Dialog
          title={path + " can’t be deleted"}
          onClose={() => setBlocked("")}
          footer={<Button onClick={() => setBlocked("")}>OK</Button>}
        >
          <p>{blocked}</p>
        </Dialog>
      )}
      {deleteTarget && (
        <Dialog
          title="Delete"
          busy={busy}
          onClose={() => { setDeleteTarget(null); setError(""); }}
          footer={(
            <>
              <Button disabled={busy} onClick={() => { setDeleteTarget(null); setError(""); }}>Cancel</Button>
              <Button
                busy={busy}
                disabled={locked}
                tone="danger"
                onClick={() => { void apply("delete", deleteTarget.path, "", deleteTarget.directory); }}
              >
                Delete
              </Button>
            </>
          )}
        >
          <p>Delete {deleteTarget.path} from disk? This cannot be undone.</p>
          {error && <p role="alert">{error}</p>}
        </Dialog>
      )}
    </>
  );
}

export function useMatches(session: CodeSession, query: string, content: boolean) {
  const version = useStore(session.store, (s) => s.version);
  const [result, setResult] = useState<{ hits: SearchHit[]; error?: string; busy?: boolean; truncated?: boolean }>({ hits: [] });
  useEffect(() => {
    if (!query) { setResult({ hits: [] }); return; }
    const ctrl = new AbortController();
    setResult({ hits: [], busy: true });
    const timer = setTimeout(() => {
      void session.api.search(query, content, ctrl.signal).then((response) => {
        if (!ctrl.signal.aborted) setResult(response);
      }).catch((error) => { if (!ctrl.signal.aborted) setResult({ hits: [], error: errorText(error) }); });
    }, 180);
    return () => { ctrl.abort(); clearTimeout(timer); };
  }, [query, content, session, version]);
  return result;
}

export function SearchTool({ session, locked, reveal, searchFocusTick }: ToolProps) {
  return <SearchPanel session={session} locked={locked} reveal={reveal} focusTick={searchFocusTick} />;
}
