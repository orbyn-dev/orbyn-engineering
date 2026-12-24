import { useEffect, useState } from "react";
import { useStore } from "zustand";
import { ChevronDown, ChevronRight, File, FilePlus2, Folder, FolderPlus, Minus, Pencil, Plus, RotateCw, Trash2 } from "lucide-react";
import { canSendPersonKey } from "../../../api/personKey";
import type { ExplorerTree } from "../../../generated/ExplorerTree";
import type { ExplorerFileAction } from "../../../generated/ExplorerFileAction";
import type { SearchHit } from "../../../generated/SearchHit";
import type { FileDiff } from "../../../generated/FileDiff";
import { Dialog } from "../../../ui/Dialog";
import { Button, IconButton } from "../../../ui/controls";
import { dirty, errorText, hasConflict, nameOf, type CodeSession } from "../session/codeSession";
import type { OpenFile } from "./useExplorerOpen";
import { useExplorerMenu } from "./useExplorerMenu";
import type { FileHandoff } from "./useFileHandoff";
import { cappedLabel, ChangeLetter, EXPLORER_PAGE, MiddleName } from "../../workspace";
import { moveTreeFocus } from "./moveTreeFocus";
import { useExplorerDrag } from "./useExplorerDrag";

type Props = { openFile?: OpenFile; files?: FileHandoff; session: CodeSession; locked: boolean; reveal(): void; refreshCheckout?(): void };
type Action = ExplorerFileAction["action"];
function Tree({ session, reveal, openFile, folder, level, select, selected, drag }: Pick<Props, "session" | "reveal"> & { openFile: OpenFile } & {
  drag: ReturnType<typeof useExplorerDrag> & Pick<ReturnType<typeof useExplorerMenu>, "fileMenu">; folder: string; level: number; selected: string; select(path: string, directory: boolean): void;
}) {
  const [tree, setTree] = useState<(ExplorerTree & { version: number })>();
  const [failure, setFailure] = useState("");
  const [filter, setFilter] = useState("");
  const [limit, setLimit] = useState(EXPLORER_PAGE);
  const expanded = useStore(session.store, s => s.expanded);
  const version = useStore(session.store, s => s.version);
  const active = useStore(session.store, s => s.active);
  useEffect(() => {
    const abort = new AbortController();
    void session.api.tree(folder, abort.signal, filter).then(value => {
      if (!abort.signal.aborted) { setTree({ ...value, version }); setFailure(""); }
    }).catch(error => { if (!abort.signal.aborted) setFailure(errorText(error)); });
    return () => abort.abort();
  }, [session, folder, version, filter]);
  if (failure) return <p role="alert">{failure}</p>;
  if (!tree) return <p role="status">Loading files…</p>;
  return <>
    {(tree.truncated || filter) && <input aria-label="Filter this folder" className="code-input" placeholder="Filter this folder" value={filter} onChange={e => { setFilter(e.target.value); setLimit(EXPLORER_PAGE); }} />}
    {tree.entries.length === 0 && <p className="code-muted">No files here</p>}
    {tree.entries.slice(0, limit).map(entry => {
      const dir = entry.kind === "directory";
      const unavailable = entry.kind === "symlink" || entry.change === "deleted";
      const open = expanded.includes(entry.path);
      const Glyph = dir ? open ? ChevronDown : ChevronRight : File;
      return <div key={entry.path}>
        <button type="button" className="code-row" style={{ paddingInlineStart: 10 + level * 14 }}
          data-change={entry.change ?? undefined} title={entry.path} data-current={entry.path === (drag.hover ?? (selected || active))} aria-expanded={dir ? open : undefined}
          {...(!dir && !unavailable ? drag.fileMenu(entry.path) : {})}
          disabled={unavailable} {...drag.row(entry.path, dir, unavailable || tree.read_only || tree.version !== version)}
          onDoubleClick={e => { if (!dir) openFile(entry.path, e.currentTarget, true); }}
          onClick={e => {
            select(entry.path, dir);
            if (dir) session.store.setState({ expanded: open ? expanded.filter(item => item !== entry.path) : [...expanded, entry.path] });
            else { openFile(entry.path, e.currentTarget); reveal(); }
          }}>
          <Glyph size={14} />{dir && <Folder size={14} />}<MiddleName text={entry.name} middle />
          {entry.change && <ChangeLetter change={entry.change} />}
        </button>
        {dir && open && <Tree {...{ session, reveal, select, selected, drag, openFile }} folder={entry.path} level={level + 1} />}
      </div>;
    })}
    {tree.entries.length > limit
      ? <Button small tone="quiet" onClick={() => setLimit(limit + EXPLORER_PAGE)}>Show {tree.entries.length - limit} more</Button>
      : tree.truncated && <p role="status">{cappedLabel(tree)}</p>}
  </>;
}

const actions = [
  ["create_file", "New file", FilePlus2], ["create_directory", "New folder", FolderPlus],
  ["move", "Rename or move", Pencil], ["delete", "Delete", Trash2],
] as const;
export function ExplorerTool({ files, session, locked, reveal, refreshCheckout, openFile = (path, _, pin) => void session.open(path, pin) }: Props) {
  const [path, setPath] = useState("");
  const [directory, setDirectory] = useState(false);
  const [action, setAction] = useState<Action>();
  const [input, setInput] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const label = actions.find(([id]) => id === action)?.[1] ?? "";
  const select = (value: string, dir: boolean) => { if (!busy) { setPath(value); setDirectory(dir); } };
  const [blocked, setBlocked] = useState("");
  const { fileMenu, popup } = useExplorerMenu(files);
  const drag = useExplorerDrag(session, locked || busy || !!action || !!blocked, move => {
    void apply("move", move.path, move.destination, move.directory, true);
  }, files);
  // A saved edit still belongs to its path while the initial disk read is pending.
  const documents = () => [...session.store.getState().docs, ...session.restoringDrafts()];
  async function begin(id: Action) {
    setError("");
    if (id === "delete" && directory && !documents().some(doc =>
      doc.file.path.startsWith(path + "/") && (dirty(doc) || doc.saving))) {
      setBusy(true);
      try {
        const tree = await session.api.tree(path);
        const present = tree.entries.filter(entry => entry.change !== "deleted").length;
        if (present || tree.truncated) {
          const n = tree.truncated ? tree.total : present;
          setBlocked(`It holds ${tree.total_at_least ? "at least " : ""}${n} item${n === 1 ? "" : "s"}. Only empty folders can be deleted.`);
          return;
        }
      } catch (failure) { setError(errorText(failure)); return; }
      finally { setBusy(false); }
    }
    const parent = directory ? path : path.split("/").slice(0, -1).join("/");
    setInput(id === "move" ? path : parent ? parent + "/" : "");
    setAction(id);
  }
  async function apply(action: Action, path: string, input: string, directory: boolean, move = false) {
    if (locked || busy || !canSendPersonKey()) return;
    const affected = documents().filter(doc => doc.file.path === path || doc.file.path.startsWith(path + "/"));
    if ((action === "move" || action === "delete") && affected.some(doc => dirty(doc) || doc.saving)) {
      setError("Save or close the edited files first."); return;
    }
    if (action === "move" && affected.some(doc => doc.file.read_only)) {
      setError("This file is read-only. Refresh files to check again."); return;
    }
    setError("");
    setBusy(true);
    try {
      const request: ExplorerFileAction = action === "move" ? { action, path, destination: input }
        : { action, path: action === "delete" ? path : input };
      await session.api.fileAction(request);
      if (action === "move" || action === "delete") {
        for (const doc of affected) if (!session.find(doc.file.path)?.saving && !dirty(session.find(doc.file.path) ?? doc)) session.close(doc.file.path, false);
      }
      if (action === "create_file" || (action === "move" && !directory)) { void session.open(input, true); reveal(); }
      if (move) {
        const parent = input.split("/").slice(0, -1).join("/");
        if (parent) session.store.setState(s => ({ expanded: [...new Set([...s.expanded, parent])] }));
      }
      session.refresh();
      select("", false);
      setAction(undefined);
    } catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }
  return <>
    <div className="code-heading"><h3>Explorer</h3>
      {actions.map(([id, title, Icon]) => <IconButton key={id} label={title} disabled={locked || busy || (!path && (id === "delete" || id === "move"))} onClick={() => void begin(id)}><Icon size={14} /></IconButton>)}
      <IconButton label="Refresh files" onClick={refreshCheckout ?? session.refresh}><RotateCw size={14} /></IconButton>
    </div>
    <button type="button" className="code-row" data-current={drag.hover === ""} {...drag.row("", true)}
      onClick={() => select("", false)}><Folder size={14} />Checkout root</button>
    {!action && error && <p role="alert">{error}</p>}
    <div role="group" aria-label="Checkout files" onKeyDown={moveTreeFocus}>
      <Tree session={session} openFile={openFile} reveal={reveal} drag={{ ...drag, fileMenu }} folder="" level={0} selected={path} select={select} />
    </div>
    {popup}
    {blocked && <Dialog title={path + " can’t be deleted"} onClose={() => setBlocked("")}
      footer={<Button onClick={() => setBlocked("")}>OK</Button>}><p>{blocked}</p></Dialog>}
    {action && <Dialog title={label} busy={busy} onClose={() => { setAction(undefined); setError(""); }} footer={<>
      <Button disabled={busy} onClick={() => { setAction(undefined); setError(""); }}>Cancel</Button>
      <Button busy={busy} disabled={locked || (action !== "delete" && !input.trim())} tone={action === "delete" ? "danger" : "primary"} type="submit" form="code-mutation">{label}</Button>
    </>}>
      <form id="code-mutation" onSubmit={e => { e.preventDefault(); void apply(action, path, input, directory); }}>
        {action === "delete" ? <p>Delete {path} from disk? This cannot be undone.</p> : <label>Path from checkout root
          <input className="code-input" data-dialog-focus aria-invalid={!!error} value={input} onChange={e => { setInput(e.target.value); setError(""); }} /></label>}
        {error && <p role="alert">{error}</p>}
      </form>
    </Dialog>}
  </>;
}

export function useMatches(session: CodeSession, query: string, content: boolean) {
  const version = useStore(session.store, s => s.version);
  const [result, setResult] = useState<{ hits: SearchHit[]; error?: string; busy?: boolean; truncated?: boolean }>({ hits: [] });
  useEffect(() => {
    if (!query) { setResult({ hits: [] }); return; }
    const ctrl = new AbortController();
    setResult({ hits: [], busy: true });
    const timer = setTimeout(() => {
      void session.api.search(query, content, ctrl.signal).then(response => {
        if (!ctrl.signal.aborted) setResult(response);
      }).catch(error => { if (!ctrl.signal.aborted) setResult({ hits: [], error: errorText(error) }); });
    }, 180);
    return () => { ctrl.abort(); clearTimeout(timer); };
  }, [query, content, session, version]);
  return result;
}

export function SearchTool({ session, locked, reveal }: Props) {
  const query = useStore(session.store, s => s.query);
  const { hits, busy, error, truncated } = useMatches(session, query, true);
  const [replacement, setReplacement] = useState("");
  const [preview, setPreview] = useState<SearchHit>();
  const [failure, setFailure] = useState("");
  const replace = (text: string) => text.replace(new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi"), () => replacement);
  async function apply(hit: SearchHit) {
    const existing = session.find(hit.path);
    if (existing && hasConflict(existing)) {
      setFailure("Resolve the file conflict in this tab before replacing.");
      return;
    }
    await session.open(hit.path, true, { line: hit.line, column: 1 });
    const doc = session.find(hit.path);
    if (!doc || doc.file.read_only || locked || !canSendPersonKey() || doc.file.binary || doc.file.truncated) { setFailure("This file cannot be edited."); return; }
    if (hasConflict(doc)) { setFailure("Resolve the file conflict in this tab before replacing."); return; }
    const lines = doc.text.split("\n");
    const line = lines[hit.line - 1];
    if (line?.replace(/\r$/, "") !== hit.text) { setFailure("This line changed or is too long. Open the file to edit it."); return; }
    lines[hit.line - 1] = replace(line);
    session.update(hit.path, { text: lines.join("\n"), pinned: true });
    setPreview(undefined);
    reveal();
  }
  return <>
    <div className="code-heading"><h3>Search</h3></div>
    <div className="code-fields">
      <input className="code-input" aria-label="Find in files" placeholder="Find in files" value={query} onChange={e => session.store.setState({ query: e.target.value })} />
      <input className="code-input" aria-label="Replace with" placeholder="Replace with" value={replacement} disabled={locked} onChange={e => setReplacement(e.target.value)} />
    </div>
    {query && <p role="status">{error || (busy ? "Searching…" : truncated ? `Partial results · ${hits.length} matching lines. Some files were skipped or a search limit was reached.` : hits.length + " matching lines")}</p>}
    {hits.map(hit => <div className="code-match" key={hit.path + ":" + hit.line}>
      <button type="button" className="code-row" title={hit.path} onClick={() => {
        void session.open(hit.path, false, { line: hit.line, column: 1 }); reveal();
      }}><span>{nameOf(hit.path)} · {hit.line}<small>{hit.text}</small></span></button>
      <Button small tone="quiet" disabled={locked} onClick={() => { setPreview(hit); setFailure(""); }}>Preview</Button>
    </div>)}
    {preview && <Dialog title={"Replace in " + preview.path + " · " + preview.line} onClose={() => setPreview(undefined)}
      footer={<><Button onClick={() => setPreview(undefined)}>Cancel</Button><Button tone="primary" onClick={() => void apply(preview)}>Apply to editor</Button></>}>
      <pre className="code-minus">{preview.text}</pre><pre className="code-plus">{replace(preview.text)}</pre>
      {failure && <p role="alert">{failure}</p>}
    </Dialog>}
  </>;
}

/** The changes endpoint may be missing on an older service. Reject unrelated JSON before
 * it reaches either the list, the patch editor, or a path-based write. */
function checkoutChanges(rows: unknown): FileDiff[] {
  if (!Array.isArray(rows)) throw new Error("Expected a list of changes.");
  const files = new Map<string, FileDiff>();
  for (const file of rows) {
    if (!file || typeof file.path !== "string" || !file.path || file.path.includes("\0")
      || file.path.split("/").some((part: string) => part === ".." || part === "." || !part)
      || typeof file.status !== "string" || !file.status.trim() || typeof file.patch !== "string"
      || !Number.isSafeInteger(file.additions) || file.additions < 0
      || !Number.isSafeInteger(file.deletions) || file.deletions < 0) {
      throw new Error("The checkout returned an invalid change.");
    }
    // Git may describe one unresolved path as both unmerged and modified.
    const conflict = /^(?:diff --cc |diff --combined |\* Unmerged path )/m.test(file.patch);
    if (conflict) files.set(file.path, { ...file, status: "conflicted" });
    else if (!files.has(file.path)) files.set(file.path, file);
  }
  return Array.from(files.values());
}

function changeLabel(file: FileDiff, worktree: boolean) {
  if (file.status === "conflicted") return "Conflict";
  if (/^(?:Binary files .* differ|GIT binary patch)/m.test(file.patch)) return "Binary";
  // The checkout API represents new, unindexed paths as working-tree additions.
  if (file.status === "untracked" || (worktree && file.status === "added")) return "Untracked";
  return file.status[0]!.toUpperCase() + file.status.slice(1);
}

export function GitTool({ session, locked, reveal, refreshCheckout }: Props) {
  const version = useStore(session.store, s => s.version);
  const [changes, setChanges] = useState<FileDiff[][] | null>(null);
  const [retry, setRetry] = useState(0);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const abort = new AbortController();
    setError(""); setChanges(null);
    void Promise.all([session.api.diff("staged", abort.signal), session.api.diff("worktree", abort.signal)])
      .then(groups => { if (!abort.signal.aborted) setChanges(groups.map(checkoutChanges)); })
      .catch(failure => { if (!abort.signal.aborted) setError("Couldn’t read changes. " + errorText(failure)); });
    return () => abort.abort();
  }, [session, version, retry]);
  async function stage(file: FileDiff, staged: boolean) {
    if (locked || busy || !canSendPersonKey()) return;
    setBusy(true);
    try { await session.api.stage({ path: file.path, staged }); session.refresh(); }
    catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }
  return <>
    <div className="code-heading"><h3>Source Control</h3><IconButton label="Refresh changes" onClick={refreshCheckout ?? session.refresh}><RotateCw size={14} /></IconButton></div>
    {error && <div role="alert"><p>{error}</p><Button small disabled={busy} onClick={() => setRetry(count => count + 1)}>Retry</Button></div>}
    {!changes && !error && <p role="status">Reading changes…</p>}
    {changes?.every(group => !group.length) && <p>Working tree clean</p>}
    {changes?.map((group, index) => group.length > 0 && <div key={index}>
      <h3>{index ? "Changes" : "Staged"} · {group.length}</h3>
      {group.map(file => <div className="code-match" key={file.path}>
        <button type="button" className="code-row" title={file.path} onClick={() => { session.store.setState({ diff: file }); reveal(); }}>
          <span>{file.path}</span><small title={file.status}>{changeLabel(file, index === 1)}</small>
        </button>
        <IconButton label={(index ? "Stage " : "Unstage ") + file.path} disabled={locked || busy} onClick={() => void stage(file, !!index)}>
          {index ? <Plus size={15} /> : <Minus size={15} />}
        </IconButton>
      </div>)}
    </div>)}
  </>;
}
