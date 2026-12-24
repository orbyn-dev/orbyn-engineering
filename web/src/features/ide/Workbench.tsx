import { languageForPath } from "../../product/composer/composerContext";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { useStore } from "zustand";
import { Columns2, Command as CommandIcon, Files, GitBranch, Plus, Save, Search, SquareTerminal, X } from "lucide-react";
import type { ExplorerWorktree } from "../../generated/ExplorerWorktree";
import { useLayoutWidth } from "../../lib/useLayout";
import { Dialog } from "../../ui/Dialog";
import { Button, IconButton } from "../../ui/controls";
import { PaneSplitter } from "../../ui/native";
import type { EditorTarget } from "./CodeEditor";
import { ExplorerTool, GitTool, SearchTool } from "./tools/CodeTools";
import { FilePicker, type Command } from "./tools/FilePicker";
import { dirty, nameOf, type CodeSession, type Document, type Point, type Tool } from "./session/codeSession";
import { useExplorerOpen } from "./tools/useExplorerOpen";
import { useFileHandoff } from "./tools/useFileHandoff";
import {
  clampTerminalHeight,
  maxTerminalHeight,
  readStoredTerminalHeight,
  TERMINAL_DEFAULT_HEIGHT,
  TERMINAL_MIN_HEIGHT,
  TerminalResizer,
  writeStoredTerminalHeight,
} from "./terminal/TerminalResizer";

const CodeEditor = lazy(() => import("./CodeEditor").then(module => ({ default: module.CodeEditor })));
const Terminal = lazy(() => import("./terminal/CodeTerminal").then(module => ({ default: module.CodeTerminal })));
const tools = [["Explorer", Files], ["Search", Search], ["Source Control", GitBranch]] as const;
const start = { line: 1, column: 1 };

type Props = { session: CodeSession; row: ExplorerWorktree; git: boolean; refreshed: number; refreshCheckout(): void };

export function Workbench({ session, row, git, refreshed, refreshCheckout }: Props) {
  const state = useStore(session.store);
  const { request, openFile } = useExplorerOpen(session);
  useEffect(() => {
    void session.restore();
    window.addEventListener("pagehide", session.persist);
    return () => {
      window.removeEventListener("pagehide", session.persist);
      session.persist();
    };
  }, [session]);
  const { docs, active, second, tool, diff, terminal, width, loading, error } = state;
  const set = session.store.setState;
  const layout = useLayoutWidth();
  const narrow = layout === "phone" || layout === "small";
  const [height, resize] = useState(() => readStoredTerminalHeight());
  const [areaHeight, setAreaHeight] = useState(0);
  const areaRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = areaRef.current;
    if (!el) return;
    const measure = () => setAreaHeight(el.clientHeight);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const terminalMax = maxTerminalHeight(areaHeight);
  const terminalHeight = clampTerminalHeight(height, areaHeight);
  const [focused, setFocused] = useState<string | null>(null);
  const [point, setPoint] = useState(start);
  const [closing, setClosing] = useState<string>();
  const [picker, setPicker] = useState<"file" | "command">();
  const [comparing, setComparing] = useState(false);
  const editor = useRef<EditorTarget | null>(null);
  const files = useFileHandoff(session, row);
  const locked = row.read_only || !!files.running || row.threads.some(thread => thread.running);
  useEffect(() => {
    if (locked) return;
    const controller = new AbortController();
    const { signal } = controller;
    // Recheck the file-level policy after the new checkout row arrives. Never
    // replace the editor text or its base revision with this read.
    async function recheck() {
      await session.restore();
      for (const { file, saving } of session.store.getState().docs) {
        if (signal.aborted) return;
        if (saving || !file.revision || file.binary || file.truncated || (!refreshed && !file.read_only)) continue;
        const fresh = await session.api.read(file.path, signal).catch(() => null);
        if (signal.aborted) return;
        const doc = session.find(file.path);
        if (!doc || doc.file !== file || doc.saving) continue;
        const readOnly = !fresh || fresh.path !== file.path || fresh.binary || fresh.read_only;
        if (file.read_only !== readOnly || (doc.conflict && doc.conflict.read_only !== readOnly)) {
          session.update(file.path, {
            file: { ...file, read_only: readOnly },
            ...(doc.conflict ? { conflict: { ...doc.conflict, read_only: readOnly } } : {}),
          });
        }
        if (!fresh) session.store.setState({ error: "Some files could not be checked and are read-only. Refresh to retry." });
      }
    }
    void recheck();
    return () => controller.abort();
  }, [session, locked, refreshed]);
  const primary = docs.find(doc => doc.file.path === active);
  const secondary = narrow ? undefined : docs.find(doc => doc.file.path === second);
  const current = secondary && focused === second ? secondary : primary;
  const toolVisible = !!tool && (git || tool !== "Source Control") && (!narrow || !terminal);
  const blocked = narrow && (toolVisible || terminal);
  const closeDoc = docs.find(doc => doc.file.path === closing);
  const reveal = () => { if (narrow) set({ tool: null, terminal: false }); };
  function pickTool(next: Tool) {
    set({ tool: next, ...(narrow ? { terminal: false } : {}) });
  }
  function toggleTerminal() { set({ terminal: !terminal, ...(narrow ? { tool: null } : {}) }); }
  function selectTab(path: string) {
    setFocused(null);
    session.select(path);
    reveal();
  }
  function close(doc: Document) {
    if (doc.saving) return;
    if (dirty(doc)) setClosing(doc.file.path);
    else session.close(doc.file.path);
  }
  function save() {
    if (current && !diff && !locked && !current.file.read_only && dirty(current)) void session.save(current.file.path);
  }
  function handoff() {
    const selection = editor.current?.selection();
    if (!selection || !current || focused !== current.file.path) { set({ error: "Select code to share first." }); return; }
    files.attach(current.file.path, selection);
  }
  const commands: Command[] = [
    { label: "Quick open", run: () => setPicker("file") },
    { label: "Show Explorer", run: () => pickTool("Explorer") },
    { label: "Find in files", run: () => pickTool("Search") },
    ...(git ? [{ label: "Show Source Control", run: () => pickTool("Source Control") }] : []),
    { label: "Toggle terminal", run: toggleTerminal },
    ...(current && !diff ? [
      { label: "Find in file", run: () => editor.current?.run("find") },
      { label: "Go to line", run: () => editor.current?.run("line") },
      { label: "Send selection to Chat", run: handoff },
      ...(!locked && !current.file.read_only && dirty(current) ? [{ label: "Save file", run: save }] : []),
    ] : []),
  ];
  useEffect(() => {
    function key(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || event.altKey ||
        document.querySelector("dialog[open], [hidden] .code-workspace")) return;
      const target = event.target;
      const term = target instanceof Element && target.closest(".code-pty");
      const mod = event.metaKey || event.ctrlKey;
      const key = event.key.toLowerCase();
      if (event.ctrlKey && key === "`") toggleTerminal();
      else if (narrow && key === "escape" && blocked) {
        const inLocal = (node: EventTarget | null) =>
          node instanceof Element && Boolean(node.closest(".term-search, .code-pty-rename-input"));
        if (inLocal(target) || inLocal(document.activeElement)) return;
        set({ tool: null, terminal: false });
      }
      else if (term || !mod) return;
      else if (key === "p") setPicker(event.shiftKey ? "command" : "file");
      else if (key === "b") { if (toolVisible) set({ tool: null }); else pickTool("Explorer"); }
      else if (key === "f" && event.shiftKey) pickTool("Search");
      else if (blocked) return;
      else if (key === "s") save();
      else if (key === "w" && diff) set({ diff: null });
      else if (key === "w" && current) close(current);
      else if ((key === "g" || key === "f") && current && !diff) editor.current?.run(key === "g" ? "line" : "find");
      else if (key === "tab" && docs.length) {
        const index = docs.findIndex(doc => doc === current);
        const next = docs[(index + (event.shiftKey ? -1 : 1) + docs.length) % docs.length];
        if (next) selectTab(next.file.path);
      } else return;
      event.preventDefault();
      event.stopPropagation();
    }
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  });
  function focus(target: EditorTarget, path: string, position: Point) {
    session.positions.set(path, position);
    editor.current = target;
    setFocused(path);
    setPoint(position);
  }
  function renderDocument(doc: Document) {
    const path = doc.file.path;
    if (doc.file.binary) return <p className="code-center">Binary file · {Number(doc.file.size).toLocaleString()} bytes</p>;
    if (doc.file.truncated) return <div className="code-center"><p>This file exceeds the preview limit.</p>
      <Button onClick={() => void session.open(path, true, undefined, true)}>Open full file</Button></div>;
    return <CodeEditor key={path} focusRequest={request} doc={doc} session={session} locked={locked || doc.file.read_only} onFocus={focus} />;
  }
  const split = docs.find(doc => doc !== primary);
  const ToolPanel = tool === "Explorer" ? ExplorerTool : tool === "Search" ? SearchTool : GitTool;
  const conflict = current?.conflict;
  useEffect(() => {
    // A desktop split becomes a single pane on a phone. Keep the unresolved
    // file visible at that transition without pinning it over later choices.
    if (narrow && conflict) set({ tool: null, terminal: false });
  }, [narrow, conflict, set]);
  const patchStyle = (line: string) => line.startsWith("+") ? "code-plus" : line.startsWith("-") ? "code-minus" : undefined;
  const dirtyCount = row.dirty && row.dirty.changed + row.dirty.untracked + row.dirty.conflicted;
  return <div className="code-grid" data-narrow={narrow || undefined}>
    <nav className="code-rail" aria-label="Code tools">
      {tools.map(([name, Glyph]) => (git || name !== "Source Control") && <IconButton key={name} label={name} pressed={toolVisible && tool === name}
        onClick={() => toolVisible && tool === name ? set({ tool: null }) : pickTool(name)}><Glyph size={20} /></IconButton>)}
      <IconButton label="Run command" onClick={() => setPicker("command")}><CommandIcon size={18} /></IconButton>
    </nav>
    {toolVisible && <>
      <aside aria-label={tool} className="code-tools" style={{ width }}>
        <ToolPanel openFile={openFile} files={files} session={session} locked={locked} reveal={reveal} refreshCheckout={refreshCheckout} />
      </aside>
      {!narrow && <PaneSplitter orientation="vertical" label="Resize side pane" onDelta={delta => set(s => ({ width: Math.max(220, Math.min(320, s.width + delta)) }))} />}
    </>}
    <div className="code-area" ref={areaRef} inert={narrow && toolVisible}>
      <div className="code-tabs" inert={blocked}>
        <div className="code-tablist" role="tablist" aria-label="Open files">
          {docs.map((doc, index) => <div className="code-tab" key={doc.file.path} data-current={!diff && current === doc}>
            <button type="button" role="tab" aria-selected={!diff && current === doc} title={doc.file.path}
              tabIndex={(current ?? docs[0]) === doc ? 0 : -1}
              aria-keyshortcuts="Delete"
              onKeyDown={event => {
                if (event.metaKey || event.ctrlKey || event.altKey || event.nativeEvent.isComposing) return;
                const list = event.currentTarget.closest('[role="tablist"]');
                if (event.key === "Delete") {
                  event.preventDefault();
                  close(doc);
                  if (!doc.saving && !dirty(doc)) requestAnimationFrame(() => {
                    if (document.activeElement !== document.body || !list?.isConnected) return;
                    const next = list.querySelector<HTMLElement>('[role="tab"][tabindex="0"]');
                    (next ?? list.parentElement?.querySelector<HTMLElement>('[aria-label="Quick open"]'))?.focus();
                  });
                  return;
                }
                const at = event.key === "Home" ? 0 : event.key === "End" ? docs.length - 1
                  : event.key === "ArrowLeft" ? (index + docs.length - 1) % docs.length
                  : event.key === "ArrowRight" ? (index + 1) % docs.length : -1;
                if (at < 0) return;
                event.preventDefault();
                selectTab(docs[at]!.file.path);
                list?.querySelectorAll<HTMLElement>('[role="tab"]')[at]?.focus();
              }}
              onDoubleClick={() => session.update(doc.file.path, { pinned: true })}
              onClick={() => selectTab(doc.file.path)}>
              {doc.pinned ? nameOf(doc.file.path) : <em>{nameOf(doc.file.path)}</em>}
            </button>
            <IconButton tabIndex={-1} disabled={doc.saving} label={"Close " + doc.file.path + (dirty(doc) ? ", unsaved changes" : "")} onClick={() => close(doc)}>
              {dirty(doc) ? <span className="code-dot" /> : <X size={13} />}
            </IconButton>
          </div>)}
        </div>
        <IconButton label="Quick open" onClick={() => setPicker("file")}><Plus size={16} /></IconButton>
        <div className="code-space" />
        {current && !diff && <IconButton label="Save file" busy={current.saving} disabled={locked || current.file.read_only || !dirty(current) || !!conflict} onClick={save}><Save size={15} /></IconButton>}
        {!narrow && split && <IconButton label="Split editor" pressed={!!second} onClick={() => set({ second: second ? null : split.file.path, diff: null })}><Columns2 size={15} /></IconButton>}
      </div>
      {error && <div className="code-banner" role="alert">{error}<IconButton label="Dismiss error" onClick={() => set({ error: "" })}><X size={14} /></IconButton></div>}
      {state.recoveryLimited && <div className="code-banner" role="status">Some edits only live in this window. Save before reloading.</div>}
      {loading && <div className="code-banner" role="status">Opening {loading}…</div>}
      {conflict && current && <div className="code-banner" role="alert">
        {nameOf(current.file.path)} changed on disk
        <Button small onClick={() => setComparing(true)}>Compare files</Button>
      </div>}
      {diff ? <div className="code-column">
        <div className="code-crumb">{diff.path} · +{diff.additions} −{diff.deletions}<div className="code-space" />
          {diff.status !== "deleted" && <Button small tone="quiet" onClick={() => void session.open(diff.path, true)}>Open file</Button>}
          <IconButton label="Close diff" onClick={() => set({ diff: null })}><X size={14} /></IconButton></div>
        <pre className="code-patch">{diff.patch.split("\n").map((line, i) => <span key={i}
          className={patchStyle(line)}>{line + "\n"}</span>)}</pre>
      </div> : primary ? <div className="code-split"><Suspense fallback={<p role="status">Loading editor…</p>}>
        {[primary, secondary].map(doc => doc && <div className="code-column" inert={blocked} key={doc.file.path}>
          <div className="code-crumb">{doc.file.path.split("/").join("  ›  ")}</div>
          {renderDocument(doc)}
        </div>)}
      </Suspense></div> : <div className="code-center">
        <Files size={32} strokeWidth={1.3} /><Button small onClick={() => setPicker("file")}>Quick open</Button>
      </div>}
      {terminal && <>
        {!narrow && <TerminalResizer height={terminalHeight} min={TERMINAL_MIN_HEIGHT} max={terminalMax} containerHeight={areaHeight} onResize={resize}
          onCommit={next => writeStoredTerminalHeight(next, areaHeight)} onReset={() => { resize(TERMINAL_DEFAULT_HEIGHT); writeStoredTerminalHeight(TERMINAL_DEFAULT_HEIGHT, areaHeight); }} />}
        <div className="code-terminal" style={{ height: terminalHeight }}><Suspense fallback={<p>Opening terminal…</p>}>
          <Terminal root={session.root} readOnly={locked} cwd={row.path}
            onOpenFileLink={(path, line, column) => { void session.open(path, true, { line, column, revealEditor: () => narrow }); }}
            onClose={() => set({ terminal: false })} />
        </Suspense></div>
      </>}
      <div className="code-status" inert={blocked}>
        {git && <Button small tone="quiet" icon={<GitBranch size={13} />} onClick={() => pickTool("Source Control")}>{row.branch || row.head}{dirtyCount ? "*" : ""}</Button>}
        {(locked || current?.file.read_only) && <span>Read only</span>}
        <div className="code-space" />
        <Button small tone="quiet" icon={<SquareTerminal size={14} />} aria-pressed={terminal} onClick={toggleTerminal}>Terminal</Button>
        {current && !diff && <>
          <button type="button" onClick={() => editor.current?.run("line")}>Ln {point.line}, Col {point.column}</button>
          <span className="code-wide">Spaces 2 · UTF-8</span><span>{languageForPath(current.file.path) ?? "Text"}</span>
        </>}
      </div>
    </div>
    {picker && <FilePicker session={session} commands={picker === "command" ? commands : undefined} close={() => setPicker(undefined)} reveal={reveal} />}
    {closeDoc && <Dialog title={"Save " + nameOf(closeDoc.file.path) + " before closing?"} onClose={() => setClosing(undefined)} busy={closeDoc.saving}
      footer={<><Button disabled={closeDoc.saving} onClick={() => setClosing(undefined)}>Cancel</Button>
        <Button disabled={closeDoc.saving} tone="danger" onClick={() => { session.close(closeDoc.file.path); setClosing(undefined); }}>Discard</Button>
        <Button tone="primary" busy={closeDoc.saving} disabled={locked || closeDoc.file.read_only} onClick={async () => {
          const path = closeDoc.file.path;
          if (await session.save(path)) session.close(path);
          else session.select(path);
          setClosing(undefined);
        }}>Save</Button></>}><p>Discarding removes your unsaved edits from this window.</p></Dialog>}
    {comparing && conflict && current && <Dialog title={"Compare " + current.file.path} className="code-compare" busy={current.saving} onClose={() => setComparing(false)}
      footer={<><Button disabled={current.saving} onClick={() => setComparing(false)}>Cancel</Button>
        <Button disabled={current.saving} onClick={() => {
          session.update(current.file.path, { text: conflict.content, file: conflict, conflict: undefined, recoveryBase: undefined }); setComparing(false);
        }}>Reload from disk</Button>
        <Button tone="primary" busy={current.saving} disabled={locked || conflict.read_only || conflict.binary} onClick={async () => {
          await session.save(current.file.path, conflict.revision); setComparing(false);
        }}>Save my version</Button></>}>
      <div className="code-comparison"><div><h3>On disk</h3><pre>{conflict.content}</pre></div><div><h3>My version</h3><pre>{current.text}</pre></div></div>
    </Dialog>}
  </div>;
}
