import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Command as CommandIcon, Files, GitBranch, Search } from "lucide-react";
import { canSendPersonKey } from "../../api/personKey";
import type { ExplorerWorktree } from "../../generated/ExplorerWorktree";
import { useLayoutWidth } from "../../lib/useLayout";
import { useUi } from "../../product/state/ui";
import { Button, IconButton } from "../../ui/controls";
import { PaneSplitter } from "../../ui/native";
import type { EditorTarget } from "./CodeEditor";
import { useIdeMode } from "./ideModeStore";
import { detectFileStats } from "./editor/editorMenu";
import { mergeFileDiffMarks, type GitChangeKind } from "./editor/gitGutter";
import { dirty, hasConflict, type CodeSession, type Document, type Point, type Tool } from "./session/codeSession";
import {
  clampTerminalHeight, maxTerminalHeight, readStoredTerminalHeight, TERMINAL_DEFAULT_HEIGHT,
  TERMINAL_MIN_HEIGHT, TerminalResizer, writeStoredTerminalHeight,
} from "./terminal/TerminalResizer";
import { ExplorerTool, SearchTool } from "./tools/CodeTools";
import { FilePicker, type Command } from "./tools/FilePicker";
import { ConflictResolverPane } from "./tools/sourceControl/ConflictResolverPane";
import { DiffViewerPane } from "./tools/sourceControl/DiffViewerPane";
import { SourceControlTool } from "./tools/sourceControl/SourceControlTool";
import { resolveCheckoutThreadId } from "./tools/sourceControl/sourceControlApi";
import { useWorkbenchDiffSync } from "./tools/sourceControl/useWorkbenchDiffSync";
import { useExplorerOpen } from "./tools/useExplorerOpen";
import { useFileHandoff } from "./tools/useFileHandoff";
import { previewKind } from "../../product/filePreview";
import { idePreviewActions, renderIdeNonCodeDocument, useIdePreviewPaths } from "./workbench/BinaryPreview";
import { BreadcrumbBar } from "./workbench/BreadcrumbBar";
import { CodeStatusBar } from "./workbench/CodeStatusBar";
import { NarrowToolSwitch, useCompactDesktopCollapse, useWorkbenchPaneBudget } from "./workbench/NarrowToolSwitch";
import { TabStrip } from "./workbench/TabStrip";
import { WorkbenchBanners, WorkbenchDialogs } from "./workbench/WorkbenchDialogs";
import {
  clampSidebarWidth, clampSplitRatio, findTabCloseFocusTarget, readStoredSidebarWidth, readStoredSplitRatio,
  revealInFinder, scheduleTabCloseFocus, SIDEBAR_DEFAULT_WIDTH, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH,
  SPLIT_DEFAULT_RATIO, SPLIT_MAX_RATIO, SPLIT_MIN_RATIO, writeStoredSidebarWidth, writeStoredSplitRatio,
} from "./workbench/tabUtils";
import { useWorkbenchMenuCommands } from "./workbench/useWorkbenchMenuCommands";
import { useWorkbenchSessionState } from "./workbench/useWorkbenchSessionState";
import { useWorkbenchShortcuts } from "./workbench/useWorkbenchShortcuts";

const CodeEditor = lazy(() => import("./CodeEditor").then((module) => ({ default: module.CodeEditor })));
const Terminal = lazy(() => import("./terminal/CodeTerminal").then((module) => ({ default: module.CodeTerminal })));
const tools = [["Explorer", Files], ["Search", Search], ["Source Control", GitBranch]] as const;
const start = { line: 1, column: 1 };
const isAgentLockReason = (reason: ExplorerWorktree["read_only_reason"]) => reason === "other_session";

type Props = { session: CodeSession; row: ExplorerWorktree; git: boolean; refreshed: number; refreshCheckout(): void };

export function Workbench({ session, row, git, refreshed, refreshCheckout }: Props) {
  const {
    docs, hasClosedTabs, active, second, tool, diff, terminal,
    width, loading, error, version, recoveryLimited,
  } = useWorkbenchSessionState(session);
  const { request, openFile, openFromPicker } = useExplorerOpen(session);
  useEffect(() => {
    const storedWidth = readStoredSidebarWidth();
    if (session.store.getState().width === SIDEBAR_DEFAULT_WIDTH && storedWidth !== SIDEBAR_DEFAULT_WIDTH) {
      session.store.setState({ width: storedWidth });
    }
    void session.restore();
    window.addEventListener("pagehide", session.persist);
    return () => {
      window.removeEventListener("pagehide", session.persist);
      session.persist();
    };
  }, [session]);

  const set = session.store.setState;
  const layout = useLayoutWidth();
  const narrow = layout === "phone" || layout === "small";
  const topBarHosted = useIdeMode((s) => s.topBarHosted);
  const uiSize = useUi((ui) => ui.typography?.uiSize ?? 16);
  const wordWrap = useUi((ui) => ui.wordWrap);
  useCompactDesktopCollapse(narrow, () => { if (session.store.getState().tool) set({ tool: null }); }, uiSize);
  const [height, resize] = useState(() => readStoredTerminalHeight());
  const [splitRatio, setSplitRatio] = useState(() => readStoredSplitRatio());
  const [searchFocusTick, setSearchFocusTick] = useState(0);
  const { previewPaths, togglePreview } = useIdePreviewPaths();
  const [areaHeight, setAreaHeight] = useState(0);
  const gridRef = useRef<HTMLDivElement>(null);
  const areaRef = useRef<HTMLDivElement>(null);
  const closeFocusCancel = useRef<(() => void) | null>(null);
  const scheduleCloseFocus = useCallback(() => {
    closeFocusCancel.current?.();
    closeFocusCancel.current = scheduleTabCloseFocus(areaRef.current);
  }, []);
  useEffect(() => () => closeFocusCancel.current?.(), []);
  const splitRef = useRef<HTMLDivElement>(null);
  const toolsRef = useRef<HTMLElement>(null);
  const splitRatioRef = useRef(splitRatio);
  const resizeSplit = (ratio: number) => {
    // PaneSplitter commits an arrow key immediately after applying its delta.
    splitRatioRef.current = clampSplitRatio(ratio);
    setSplitRatio(splitRatioRef.current);
  };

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
  const [gitMarks, setGitMarks] = useState<Map<string, ReadonlyMap<number, GitChangeKind>>>(() => new Map());
  const editor = useRef<EditorTarget | null>(null);
  const editors = useRef(new Map<string, EditorTarget>());
  const files = useFileHandoff(session, row);
  const runningThread = row.threads.find((thread) => thread.running);
  const blockerThreadId = row.blocking_thread_id || runningThread?.id || (files.running ? files.target : undefined);
  const blockerThreadTitle = row.blocking_thread_title || runningThread?.title || undefined;
  const agentLocked = Boolean(row.blocking_thread_id)
    || (row.read_only && isAgentLockReason(row.read_only_reason))
    || Boolean(files.running)
    || row.threads.some((thread) => thread.running);
  const browserReadOnly = !canSendPersonKey();
  const locked = row.read_only || agentLocked || browserReadOnly;

  const hasOpenDocs = docs.length > 0;
  const gitSignal = `${row.head}:${row.branch ?? ""}:${row.dirty?.changed ?? 0}:${row.dirty?.untracked ?? 0}:${row.dirty?.conflicted ?? 0}`;
  useEffect(() => {
    if (!git || !hasOpenDocs || typeof session.api.diff !== "function") {
      setGitMarks(new Map());
      return;
    }
    const abort = new AbortController();
    void Promise.all([
      session.api.diff("worktree", abort.signal).catch(() => []),
      session.api.diff("staged", abort.signal).catch(() => []),
    ]).then(([worktree, staged]) => {
      if (!abort.signal.aborted) {
        setGitMarks(mergeFileDiffMarks([...(Array.isArray(worktree) ? worktree : []), ...(Array.isArray(staged) ? staged : [])]));
      }
    }).catch(() => undefined);
    return () => abort.abort();
  }, [session, git, hasOpenDocs, version, refreshed, gitSignal]);

  const recheckRef = useRef({ session, refreshed, locked });
  useEffect(() => {
    if (locked) {
      recheckRef.current = { session, refreshed, locked };
      return;
    }
    const prev = recheckRef.current;
    const recheckAll = prev.refreshed !== refreshed || (prev.session === session && prev.locked);
    const controller = new AbortController();
    const { signal } = controller;
    async function recheck() {
      await session.restore();
      for (const { file, saving, conflictKind } of session.store.getState().docs) {
        if (signal.aborted) return;
        if (saving || conflictKind === "deleted_on_disk" || !file.revision || file.binary || file.truncated || (!recheckAll && !file.read_only)) continue;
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
      if (!signal.aborted) recheckRef.current = { session, refreshed, locked };
    }
    void recheck();
    return () => controller.abort();
  }, [session, locked, refreshed]);

  const primary = docs.find((doc) => doc.file.path === active);
  const secondary = narrow ? undefined : docs.find((doc) => doc.file.path === second);
  const current = secondary && focused === second ? secondary : primary;
  const currentEditable = !!current && !diff && !current.file.binary && !current.file.truncated;
  const currentPath = current?.file.path ?? null;
  const currentText = currentEditable && current ? current.text : null;
  const fileStats = useMemo(
    () => (currentText !== null ? detectFileStats(currentText) : null),
    [currentText],
  );

  useEffect(() => {
    if (!currentEditable) {
      editor.current = null;
      return;
    }
    if (currentPath) {
      editor.current = editors.current.get(currentPath) ?? null;
      setPoint(session.positions.get(currentPath) ?? start);
    }
  }, [currentEditable, currentPath, session]);

  const activeEditor = () => {
    if (!currentEditable || !current) return null;
    return editors.current.get(current.file.path) ?? (focused === current.file.path ? editor.current : null);
  };
  const terminalVisible = !browserReadOnly && terminal;
  const toolVisible = !!tool && (!narrow || !terminalVisible);
  const { toolOverlay } = useWorkbenchPaneBudget({
    gridRef, narrow, toolVisible, diffActive: Boolean(diff), sidebarWidth: width, uiSize,
    onCollapseTool: () => { if (session.store.getState().tool) set({ tool: null }); },
  });
  const blocked = (narrow && (toolVisible || terminalVisible)) || (toolOverlay && toolVisible);
  const closeDoc = docs.find((doc) => doc.file.path === closing);
  const split = docs.find((doc) => doc !== primary);
  const reveal = () => { if (narrow) set({ tool: null, terminal: false }); else if (toolOverlay) set({ tool: null }); };
  const diffSync = useWorkbenchDiffSync(session, diff, reveal, narrow);
  const scmThreadId = resolveCheckoutThreadId(row, files.target);

  function pickTool(next: Tool) {
    set({ tool: next, ...(narrow ? { terminal: false } : {}) });
  }
  function focusSidebar(next: Tool) {
    pickTool(next);
    if (next === "Search") setSearchFocusTick((n) => n + 1);
    requestAnimationFrame(() => {
      const aside = toolsRef.current;
      if (!aside) return;
      if (next === "Search") {
        const input = aside.querySelector<HTMLInputElement>('input[aria-label="Find in files"], input');
        if (input) { input.focus(); input.select(); }
        return;
      }
      const focusable = aside.querySelector<HTMLElement>(".code-row:not(:disabled), button:not(:disabled)");
      focusable?.focus();
    });
  }
  function toggleTerminal() {
    if (browserReadOnly) return;
    set({ terminal: !terminal, ...(narrow ? { tool: null } : {}) });
  }
  function toggleSplit() {
    if (!narrow && split) set({ second: second ? null : split.file.path, diff: null });
  }
  function openInSplit(path: string) {
    if (narrow || docs.length <= 1) return;
    if (path !== active) set({ second: path, diff: null });
    else {
      const other = docs.find((doc) => doc.file.path !== path);
      if (other) set({ second: other.file.path, diff: null });
    }
  }
  function selectTab(path: string) {
    setFocused(null);
    session.select(path);
    reveal();
  }
  function close(doc: Document) {
    const live = session.find(doc.file.path);
    if (!live || live.saving) return;
    if (dirty(live)) setClosing(live.file.path);
    else { session.close(live.file.path); scheduleCloseFocus(); }
  }
  function save() {
    if (current && !diff && !locked && !current.file.read_only && !hasConflict(current) && dirty(current)) {
      void session.save(current.file.path);
    }
  }
  function saveAll() {
    if (!locked) void session.saveAll();
  }
  function handoff(requireSelection = true) {
    if (!current || diff) { set({ error: "Open a file to share first." }); return; }
    const target = activeEditor();
    const selection = target?.selection() ?? undefined;
    if (requireSelection && (!selection || focused !== current.file.path)) {
      set({ error: "Select code to share first." });
      return;
    }
    files.attach(current.file.path, selection);
  }

  const shortcutDeps = {
    session, docs, current, currentEditable, diffActive: Boolean(diff), blocked, narrow,
    toolVisible, browserReadOnly, canSplit: Boolean(split), activeEditor, pickTool, focusSidebar,
    toggleTerminal, toggleSplit, selectTab, close, save, saveAll, handoff, openPicker: setPicker,
  };
  useWorkbenchShortcuts(shortcutDeps);
  useWorkbenchMenuCommands(shortcutDeps, diff?.path ?? null);

  const hasDirtySavable = !locked && docs.some((doc) => !doc.file.read_only && !hasConflict(doc) && dirty(doc));
  const commands: Command[] = [
    { label: "Quick open", run: () => setPicker("file") },
    { label: "Show Explorer", run: () => focusSidebar("Explorer") },
    { label: "Find in files", run: () => focusSidebar("Search") },
    { label: "Show Source Control", run: () => pickTool("Source Control") },
    ...(!browserReadOnly ? [{ label: "Toggle terminal", run: toggleTerminal }] : []),
    ...(!narrow && split ? [{ label: "Toggle split editor", run: toggleSplit }] : []),
    ...(hasClosedTabs ? [{ label: "Reopen closed tab", run: () => void session.reopenClosed() }] : []),
    ...(hasDirtySavable ? [{ label: "Save all files", run: saveAll }] : []),
    { label: wordWrap ? "Disable word wrap" : "Enable word wrap", run: () => useUi.getState().setPrefs({ wordWrap: !wordWrap }) },
    ...(currentEditable && current ? [
      { label: "Find in file", run: () => activeEditor()?.run("find") },
      { label: "Go to line", run: () => activeEditor()?.run("line") },
      { label: "Send selection to Chat", run: () => handoff(true) },
      { label: "Send file or selection to Chat", run: () => handoff(false) },
      ...(previewKind(current.file.path) ? [{ label: previewPaths.has(current.file.path) ? "Show code editor" : "Preview file", run: () => togglePreview(current.file.path) }] : []),
      ...(!locked && !current.file.read_only && !hasConflict(current) && dirty(current) ? [{ label: "Save file", run: save }] : []),
    ] : []),
  ];

  function focus(target: EditorTarget, path: string, position: Point) {
    session.positions.set(path, position);
    editors.current.set(path, target);
    editor.current = target;
    setFocused(path);
    setPoint(position);
  }
  function unmountEditor(target: EditorTarget, path: string) {
    if (editors.current.get(path) === target) editors.current.delete(path);
    if (editor.current === target) editor.current = null;
    setFocused((previous) => (previous === path ? null : previous));
  }
  function renderDocument(doc: Document) {
    const path = doc.file.path;
    const nonCode = renderIdeNonCodeDocument(doc, session, row, files, previewPaths.has(path));
    if (nonCode) return nonCode;
    return (
      <CodeEditor
        key={path}
        focusRequest={request}
        doc={doc}
        session={session}
        locked={locked || doc.file.read_only}
        cwd={row.path}
        gitMarks={gitMarks.get(path)}
        onRevealInFinder={(targetPath) => { void revealInFinder(session, targetPath); }}
        onSendSelection={files.target ? (sel) => files.attach(path, sel) : undefined}
        onFocus={focus}
        onUnmount={unmountEditor}
      />
    );
  }

  const ToolPanel = tool === "Explorer" ? ExplorerTool : tool === "Search" ? SearchTool : SourceControlTool;
  const conflict = current?.conflict;
  const deletedOnDisk = current?.conflictKind === "deleted_on_disk";
  const currentConflicted = !!conflict || deletedOnDisk;
  useEffect(() => {
    if (narrow && currentConflicted) set({ tool: null, terminal: false });
  }, [narrow, currentConflicted, set]);

  const dirtyCount = row.dirty && row.dirty.changed + row.dirty.untracked + row.dirty.conflicted;
  const sidebarWidth = clampSidebarWidth(width);

  async function saveBeforeClose(doc: Document) {
    const path = doc.file.path;
    if (doc.conflict) {
      session.select(path); setFocused(path); setClosing(undefined); setComparing(true);
      return;
    }
    if (doc.conflictKind === "deleted_on_disk") {
      if (await session.save(path, null)) session.close(path); else session.select(path);
      setClosing(undefined);
      return;
    }
    if (await session.save(path)) {
      session.close(path); setClosing(undefined);
      return;
    }
    const latest = session.find(path);
    session.select(path); setFocused(path); setClosing(undefined);
    if (latest?.conflict) setComparing(true);
  }

  return (
    <div ref={gridRef} className="code-grid" data-narrow={narrow || undefined} data-tool-overlay={toolOverlay || undefined}>
      {!narrow && (
        <nav className="code-rail" aria-label="Code tools">
          {tools.map(([name, Glyph]) => (
            <IconButton
              key={name}
              label={name}
              pressed={toolVisible && tool === name}
              onClick={() => (toolVisible && tool === name ? set({ tool: null }) : pickTool(name))}
            >
              <Glyph size={20} />
            </IconButton>
          ))}
          <IconButton label="Run command" onClick={() => setPicker("command")}><CommandIcon size={18} /></IconButton>
        </nav>
      )}
      {toolVisible && (
        <>
          <aside ref={toolsRef} aria-label={tool} className="code-tools" style={{ width: sidebarWidth }}>
            {narrow && <NarrowToolSwitch tool={tool} onPick={pickTool} />}
            <ToolPanel
              openFile={openFile} files={files} session={session} locked={locked} reveal={reveal}
              refreshCheckout={refreshCheckout} cwd={row.path} searchFocusTick={searchFocusTick}
              row={row} git={git} agentLocked={agentLocked} browserReadOnly={browserReadOnly}
              diffScope={diffSync.diffScope} sharedBusy={diffSync.mutating} runExclusive={diffSync.runExclusive}
              onOpenDiff={diffSync.openDiff} onDiffListsLoaded={diffSync.syncFromLists}
            />
          </aside>
          {!narrow && !toolOverlay && (
            <div className="code-splitter-host" onDoubleClick={() => { set({ width: SIDEBAR_DEFAULT_WIDTH }); writeStoredSidebarWidth(SIDEBAR_DEFAULT_WIDTH); }}>
              <PaneSplitter
                orientation="vertical" label="Resize side pane"
                value={sidebarWidth} min={SIDEBAR_MIN_WIDTH} max={SIDEBAR_MAX_WIDTH} valueText={`${Math.round(sidebarWidth)} px`}
                onDelta={(delta) => set((s) => ({ width: clampSidebarWidth(clampSidebarWidth(s.width) + delta) }))}
                onResizeEnd={() => writeStoredSidebarWidth(session.store.getState().width)}
              />
            </div>
          )}
        </>
      )}
      <div className="code-area" ref={areaRef} inert={(narrow || toolOverlay) && toolVisible}>
        <TabStrip
          session={session}
          docs={docs}
          current={current}
          active={active}
          second={second}
          diffActive={Boolean(diff)}
          narrow={narrow}
          blocked={blocked}
          locked={locked}
          currentConflicted={currentConflicted}
          canSplit={Boolean(split)}
          cwd={row.path}
          showQuickOpen={!topBarHosted}
          onSelect={selectTab}
          onClose={close}
          onTabsClosed={scheduleCloseFocus}
          onOpenPicker={() => setPicker("file")}
          onSave={save}
          onToggleSplit={toggleSplit}
          onOpenInSplit={openInSplit}
        />
        <WorkbenchBanners
          session={session}
          browserReadOnly={browserReadOnly}
          agentLocked={agentLocked}
          blockerThreadId={blockerThreadId}
          blockerThreadTitle={blockerThreadTitle}
          error={error}
          recoveryLimited={recoveryLimited}
          loading={loading}
          current={current}
          diffActive={Boolean(diff)}
          conflict={conflict}
          deletedOnDisk={deletedOnDisk}
          locked={locked}
          onCompare={() => setComparing(true)}
        />
        {diff ? (
          <DiffViewerPane
            session={session}
            diff={diff}
            diffScope={diffSync.diffScope}
            otherScopeAvailable={diffSync.otherScopeAvailable}
            threadId={scmThreadId}
            locked={locked}
            browserReadOnly={browserReadOnly}
            sharedBusy={diffSync.mutating}
            runExclusive={diffSync.runExclusive}
            cleanNotice={diffSync.cleanNotice}
            onSelectScope={diffSync.selectScope}
            onAfterMutation={diffSync.afterDiffMutation}
            onJumpToLine={diffSync.jumpToLine}
            onOpenFile={(path) => { void session.open(path, true); }}
            onClose={() => set({ diff: null })}
          />
        ) : primary ? (
          <div className="code-split" ref={splitRef} data-split={secondary ? "true" : undefined}>
            <Suspense fallback={<p role="status">Loading editor…</p>}>
              <div
                className="code-column"
                inert={blocked}
                data-pane-active={current === primary ? "true" : undefined}
                style={secondary ? { flex: `0 0 ${(splitRatio * 100).toFixed(2)}%` } : undefined}
                key={primary.file.path}
              >
                <BreadcrumbBar session={session} path={primary.file.path} onOpenFile={(p) => openFromPicker(p)} actions={idePreviewActions(primary, previewPaths.has(primary.file.path), togglePreview)} />
                {renderDocument(primary)}
              </div>
              {secondary && (
                <>
                  <div className="code-splitter-host" onDoubleClick={() => { resizeSplit(SPLIT_DEFAULT_RATIO); writeStoredSplitRatio(SPLIT_DEFAULT_RATIO); }}>
                    <PaneSplitter
                      orientation="vertical" label="Resize split editor"
                      value={Math.round(splitRatio * 100)} min={Math.round(SPLIT_MIN_RATIO * 100)} max={Math.round(SPLIT_MAX_RATIO * 100)} valueText={`${Math.round(splitRatio * 100)}%`}
                      onDelta={(delta) => resizeSplit(splitRatioRef.current + delta / (splitRef.current?.clientWidth || 800))}
                      onResizeEnd={() => writeStoredSplitRatio(splitRatioRef.current)}
                    />
                  </div>
                  <div
                    className="code-column"
                    inert={blocked}
                    data-pane-active={current === secondary ? "true" : undefined}
                    key={secondary.file.path}
                  >
                    <BreadcrumbBar session={session} path={secondary.file.path} onOpenFile={(p) => openFromPicker(p)} actions={idePreviewActions(secondary, previewPaths.has(secondary.file.path), togglePreview)} />
                    {renderDocument(secondary)}
                  </div>
                </>
              )}
            </Suspense>
          </div>
        ) : (
          <div className="code-center">
            <Files size={32} strokeWidth={1.3} />
            <Button small onClick={() => setPicker("file")}>Quick open</Button>
          </div>
        )}
        {terminalVisible && (
          <>
            {!narrow && (
              <TerminalResizer
                height={terminalHeight}
                min={TERMINAL_MIN_HEIGHT}
                max={terminalMax}
                containerHeight={areaHeight}
                onResize={resize}
                onCommit={(next) => writeStoredTerminalHeight(next, areaHeight)}
                onReset={() => { resize(TERMINAL_DEFAULT_HEIGHT); writeStoredTerminalHeight(TERMINAL_DEFAULT_HEIGHT, areaHeight); }}
              />
            )}
            <div className="code-terminal" style={{ height: terminalHeight }}>
              <Suspense fallback={<p>Opening terminal…</p>}>
                <Terminal
                  root={session.root}
                  readOnly={locked}
                  cwd={row.path}
                  onOpenFileLink={(path, line, column) => { void session.open(path, true, { line, column, revealEditor: () => narrow }); }}
                  onClose={() => set({ terminal: false })}
                />
              </Suspense>
            </div>
          </>
        )}
        {!(narrow && docs.length === 0 && !diff && !terminalVisible) && (
          <CodeStatusBar
            git={git}
            row={row}
            dirtyCount={dirtyCount ?? 0}
            locked={locked}
            topBarHosted={topBarHosted}
            narrow={narrow}
            blocked={blocked}
            browserReadOnly={browserReadOnly}
            terminalVisible={terminalVisible}
            current={current}
            currentEditable={currentEditable}
            fileStats={fileStats}
            point={point}
            wordWrap={wordWrap}
            onPickTool={pickTool}
            onToggleTerminal={toggleTerminal}
            onGoToLine={() => activeEditor()?.run("line")}
          />
        )}
      </div>
      {picker && (
        <FilePicker
          session={session}
          commands={picker === "command" ? commands : undefined}
          close={() => setPicker(undefined)}
          reveal={reveal}
          onSelectFile={openFromPicker}
        />
      )}
      <WorkbenchDialogs
        session={session}
        closeDoc={closeDoc}
        locked={locked}
        fallbackFocus={() => findTabCloseFocusTarget(areaRef.current)}
        onDismissClose={() => setClosing(undefined)}
        onSaveBeforeClose={saveBeforeClose}
      />
      {comparing && conflict && current && (
        <ConflictResolverPane
          session={session}
          current={current}
          conflict={conflict}
          locked={locked}
          browserReadOnly={browserReadOnly}
          onClose={() => setComparing(false)}
        />
      )}
    </div>
  );
}
