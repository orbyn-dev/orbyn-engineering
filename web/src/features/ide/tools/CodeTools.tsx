import { useEffect, useState } from "react";
import { useStore } from "zustand";
import { ChevronDown, ChevronRight, File, FilePlus2, Folder, FolderPlus, Minus, Pencil, Plus, RotateCw, Trash2 } from "lucide-react";
import type { ExplorerTree } from "../../../generated/ExplorerTree";
import type { ExplorerFileAction } from "../../../generated/ExplorerFileAction";
import type { SearchHit } from "../../../generated/SearchHit";
import type { FileDiff } from "../../../generated/FileDiff";
import { Dialog } from "../../../ui/Dialog";
import { Button, IconButton } from "../../../ui/controls";
import { dirty, errorText, nameOf, type CodeSession } from "../session/codeSession";

type Props = { session: CodeSession; locked: boolean; reveal(): void; refreshCheckout?(): void };
type Action = ExplorerFileAction["action"];
function Tree({ session, reveal, folder, level, select, selected }: Pick<Props, "session" | "reveal"> & {
  folder: string; level: number; selected: string; select(path: string, directory: boolean): void;
}) {
  const [tree, setTree] = useState<ExplorerTree>();
  const [failure, setFailure] = useState("");
  const [filter, setFilter] = useState("");
  const expanded = useStore(session.store, s => s.expanded);
  const version = useStore(session.store, s => s.version);
  const active = useStore(session.store, s => s.active);
  useEffect(() => {
    const abort = new AbortController();
    void session.api.tree(folder, abort.signal, filter).then(value => {
      if (!abort.signal.aborted) { setTree(value); setFailure(""); }
    }).catch(error => { if (!abort.signal.aborted) setFailure(errorText(error)); });
    return () => abort.abort();
  }, [session, folder, version, filter]);
  if (failure) return <p role="alert">{failure}</p>;
  if (!tree) return <p role="status">Loading files…</p>;
  return <>
    {(tree.truncated || filter) && <input aria-label="Filter this folder" className="code-input" placeholder="Filter this folder" value={filter} onChange={e => setFilter(e.target.value)} />}
    {tree.entries.length === 0 && <p className="code-muted">No files here</p>}
    {tree.entries.map(entry => {
      const dir = entry.kind === "directory";
      const open = expanded.includes(entry.path);
      const Glyph = dir ? open ? ChevronDown : ChevronRight : File;
      return <div key={entry.path}>
        <button type="button" className="code-row" style={{ paddingInlineStart: 10 + level * 14 }}
          title={entry.path} data-current={entry.path === (selected || active)} aria-expanded={dir ? open : undefined}
          disabled={entry.kind === "symlink" || entry.change === "deleted"}
          onDoubleClick={() => { if (!dir) void session.open(entry.path, true); }}
          onClick={() => {
            select(entry.path, dir);
            if (dir) session.store.setState({ expanded: open ? expanded.filter(item => item !== entry.path) : [...expanded, entry.path] });
            else { void session.open(entry.path); reveal(); }
          }}>
          <Glyph size={14} />{dir && <Folder size={14} />}<span>{entry.name}</span>
          {entry.change && <small title={entry.change}>{entry.change === "conflicted" ? "!" : entry.change[0]?.toUpperCase()}</small>}
        </button>
        {dir && open && <Tree {...{ session, reveal, select, selected }} folder={entry.path} level={level + 1} />}
      </div>;
    })}
  </>;
}

const actions = [
  ["create_file", "New file", FilePlus2], ["create_directory", "New folder", FolderPlus],
  ["move", "Rename or move", Pencil], ["delete", "Delete", Trash2],
] as const;
export function ExplorerTool({ session, locked, reveal, refreshCheckout }: Props) {
  const [path, setPath] = useState("");
  const [directory, setDirectory] = useState(false);
  const [action, setAction] = useState<Action>();
  const [input, setInput] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const label = actions.find(([id]) => id === action)?.[1] ?? "";
  const select = (value: string, dir: boolean) => { setPath(value); setDirectory(dir); };
  async function apply() {
    if (!action || locked || busy) return;
    const affected = session.store.getState().docs.filter(doc => doc.file.path === path || doc.file.path.startsWith(path + "/"));
    if ((action === "move" || action === "delete") && affected.some(doc => dirty(doc) || doc.saving)) {
      setError("Save or close the edited files first."); return;
    }
    setBusy(true);
    try {
      const request: ExplorerFileAction = action === "move" ? { action, path, destination: input }
        : { action, path: action === "delete" ? path : input };
      await session.api.fileAction(request);
      if (action === "move" || action === "delete") {
        for (const doc of affected) if (!session.find(doc.file.path)?.saving && !dirty(session.find(doc.file.path) ?? doc)) session.close(doc.file.path);
      }
      if (action === "create_file" || (action === "move" && !directory)) { void session.open(input, true); reveal(); }
      session.refresh();
      select("", false);
      setAction(undefined);
    } catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }
  return <>
    <div className="code-heading"><h3>Explorer</h3>
      {actions.map(([id, title, Icon]) => <IconButton key={id} label={title} disabled={locked || (!path && (id === "delete" || id === "move"))} onClick={() => {
        const parent = directory ? path : path.split("/").slice(0, -1).join("/");
        setInput(id === "move" ? path : parent ? parent + "/" : ""); setAction(id); setError("");
      }}><Icon size={14} /></IconButton>)}
      <IconButton label="Refresh files" onClick={refreshCheckout ?? session.refresh}><RotateCw size={14} /></IconButton>
    </div>
    <Tree session={session} reveal={reveal} folder="" level={0} selected={path} select={select} />
    {action && <Dialog title={label} busy={busy} onClose={() => setAction(undefined)} footer={<>
      <Button disabled={busy} onClick={() => setAction(undefined)}>Cancel</Button>
      <Button busy={busy} disabled={locked || (action !== "delete" && !input.trim())} tone={action === "delete" ? "danger" : "primary"} type="submit" form="code-mutation">{label}</Button>
    </>}>
      <form id="code-mutation" onSubmit={e => { e.preventDefault(); void apply(); }}>
        {action === "delete" ? <p>Delete {path} from disk? This cannot be undone.</p> : <label>Path from checkout root
          <input className="code-input" data-dialog-focus value={input} onChange={e => setInput(e.target.value)} /></label>}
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
    await session.open(hit.path, true, { line: hit.line, column: 1 });
    const doc = session.find(hit.path);
    if (!doc || doc.file.read_only || locked || doc.file.binary || doc.file.truncated) { setFailure("This file cannot be edited."); return; }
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

export function GitTool({ session, locked, reveal, refreshCheckout }: Props) {
  const version = useStore(session.store, s => s.version);
  const [changes, setChanges] = useState<FileDiff[][] | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const abort = new AbortController();
    setError(""); setChanges(null);
    void Promise.all([session.api.diff("staged", abort.signal), session.api.diff("worktree", abort.signal)])
      .then(groups => { if (!abort.signal.aborted) setChanges(groups); })
      .catch(failure => { if (!abort.signal.aborted) setError(errorText(failure)); });
    return () => abort.abort();
  }, [session, version]);
  async function stage(file: FileDiff, staged: boolean) {
    setBusy(true);
    try { await session.api.stage({ path: file.path, staged }); session.refresh(); }
    catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }
  return <>
    <div className="code-heading"><h3>Source Control</h3><IconButton label="Refresh changes" onClick={refreshCheckout ?? session.refresh}><RotateCw size={14} /></IconButton></div>
    {error && <p role="alert">{error}</p>}
    {!changes && !error && <p role="status">Reading changes…</p>}
    {changes?.every(group => !group.length) && <p>Working tree clean</p>}
    {changes?.map((group, index) => group.length > 0 && <div key={index}>
      <h3>{index ? "Changes" : "Staged"} · {group.length}</h3>
      {group.map(file => <div className="code-match" key={file.path}>
        <button type="button" className="code-row" title={file.path} onClick={() => { session.store.setState({ diff: file }); reveal(); }}>
          <span>{file.path}</span><small>{file.status[0]?.toUpperCase()}</small>
        </button>
        <IconButton label={(index ? "Stage " : "Unstage ") + file.path} disabled={locked || busy} onClick={() => void stage(file, !!index)}>
          {index ? <Plus size={15} /> : <Minus size={15} />}
        </IconButton>
      </div>)}
    </div>)}
  </>;
}
