import { FileCode2, FolderTree, MessageSquare, SquareTerminal, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { IdeDockState } from "../../api/types";
import { useLayoutWidth } from "../../lib/useLayout";
import type { Route } from "../../product/state/route";
import { fileName, isFileTab, issueTabLabel, parseFileTab, useUi, type FileTabId } from "../../product/state/ui";
import { NativeButton } from "../../ui/native";
import { FileTab, TerminalDrawerBody } from "../panels";
import { Explorer } from "../workspace";
import {
  clampTerminalHeight,
  readStoredTerminalHeight,
  TERMINAL_DEFAULT_HEIGHT,
  TERMINAL_MIN_HEIGHT,
  TerminalResizer,
  writeStoredTerminalHeight,
} from "./TerminalResizer";
import "./ideWorkspace.css";

type NarrowPane = "explorer" | "editor" | "terminal" | "thread";

const NARROW_TABS: readonly { id: NarrowPane; label: string }[] = [
  { id: "explorer", label: "Explorer" },
  { id: "editor", label: "Editor" },
  { id: "terminal", label: "Terminal" },
  { id: "thread", label: "Thread" },
];

function fileTabInfo(id: FileTabId): { label: string; title: string } {
  const target = parseFileTab(id);
  if (!target) return { label: "File", title: "File" };
  if (target.kind === "issue") {
    const label = issueTabLabel(target.key);
    return { label, title: label };
  }
  if (target.kind === "worktree") return { label: "Worktree", title: "Worktree" };
  if (target.kind === "attachment") return { label: target.name, title: target.name };
  return { label: fileName(target.path), title: target.path };
}

export interface IdeWorkspaceProps {
  active: boolean;
  route: Route;
  dock: IdeDockState;
  onToggleDock(): void;
  children: ReactNode;
}

/**
 * Integrated built-in IDE workspace wrapping `<main>` at a fixed React tree slot
 * so ADE <-> IDE transitions never unmount or reload the live thread.
 */
export function IdeWorkspace({ active, route, dock, onToggleDock, children }: IdeWorkspaceProps) {
  const layout = useLayoutWidth();
  const narrow = layout === "phone" || layout === "small";
  const [explorerOpen, setExplorerOpen] = useState(true);
  const [terminalOpen, setTerminalOpen] = useState(true);
  const [narrowPane, setNarrowPane] = useState<NarrowPane>("editor");

  const panelTabOrder = useUi((state) => state.panelTabOrder);
  const panelTab = useUi((state) => state.panelTab);
  const openPanelTab = useUi((state) => state.openPanelTab);
  const closePanelTab = useUi((state) => state.closePanelTab);

  const fileTabs = useMemo(
    () => panelTabOrder.filter((tab): tab is FileTabId => isFileTab(tab)),
    [panelTabOrder],
  );

  const activeFileTab: FileTabId | null =
    panelTab && isFileTab(panelTab) && fileTabs.includes(panelTab)
      ? panelTab
      : (fileTabs[0] ?? null);

  const prevPanelTab = useRef(panelTab);
  useEffect(() => {
    if (panelTab !== prevPanelTab.current) {
      prevPanelTab.current = panelTab;
      if (active && narrow && panelTab && isFileTab(panelTab)) {
        setNarrowPane("editor");
      }
    }
  }, [active, narrow, panelTab]);

  const activeThreadId = route.name === "thread" ? route.id : null;
  const showExplorer = active && (narrow ? narrowPane === "explorer" : explorerOpen);
  const showEditor = active && (narrow ? narrowPane === "editor" : true);
  const showTerminal = active && (narrow ? narrowPane === "terminal" : terminalOpen);
  const showCenter = active && (showEditor || showTerminal);
  const showThread = !active || (narrow ? narrowPane === "thread" : dock === "docked");

  const centerRef = useRef<HTMLElement>(null);
  const [containerHeight, setContainerHeight] = useState(0);
  const [terminalHeight, setTerminalHeight] = useState<number>(() => readStoredTerminalHeight());

  useEffect(() => {
    const element = centerRef.current;
    if (!element || !showCenter) return;
    const measure = () => setContainerHeight(element.clientHeight);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [showCenter]);

  const maxTerminalHeight = useMemo(
    () => clampTerminalHeight(Number.MAX_SAFE_INTEGER, containerHeight || undefined),
    [containerHeight],
  );
  const effectiveTerminalHeight = clampTerminalHeight(terminalHeight, containerHeight || undefined);

  return (
    <div
      className="ide-stage"
      data-ide-active={active ? "true" : "false"}
      data-ide-narrow={active && narrow ? "true" : undefined}
    >
      {active ? (
        <div className="ide-toolbar" role="toolbar" aria-label="IDE workspace panes">
          {narrow ? (
            <div className="ide-narrow-tabs" role="tablist" aria-label="IDE panes">
              {NARROW_TABS.map((pane) => {
                const selected = narrowPane === pane.id;
                const icon =
                  pane.id === "explorer" ? <FolderTree size={14} aria-hidden />
                  : pane.id === "editor" ? <FileCode2 size={14} aria-hidden />
                  : pane.id === "terminal" ? <SquareTerminal size={14} aria-hidden />
                  : <MessageSquare size={14} aria-hidden />;
                return (
                  <NativeButton
                    key={pane.id}
                    variant="ghost"
                    size="sm"
                    role="tab"
                    className="ide-narrow-tab"
                    icon={icon}
                    aria-selected={selected}
                    data-active={selected || undefined}
                    onClick={() => setNarrowPane(pane.id)}
                  >
                    {pane.label}
                  </NativeButton>
                );
              })}
            </div>
          ) : (
            <>
              <NativeButton
                variant="ghost"
                size="sm"
                className="ide-toolbar-btn"
                icon={<FolderTree size={14} aria-hidden />}
                aria-pressed={explorerOpen}
                data-active={explorerOpen || undefined}
                onClick={() => setExplorerOpen((open) => !open)}
              >
                Explorer
              </NativeButton>
              <NativeButton
                variant="ghost"
                size="sm"
                className="ide-toolbar-btn"
                icon={<SquareTerminal size={14} aria-hidden />}
                aria-pressed={terminalOpen}
                data-active={terminalOpen || undefined}
                onClick={() => setTerminalOpen((open) => !open)}
              >
                Terminal
              </NativeButton>
              <NativeButton
                variant="ghost"
                size="sm"
                className="ide-toolbar-btn"
                icon={<MessageSquare size={14} aria-hidden />}
                aria-pressed={dock === "docked"}
                data-active={dock === "docked" || undefined}
                onClick={onToggleDock}
              >
                Thread
              </NativeButton>
            </>
          )}
        </div>
      ) : null}

      <div className="ide-grid">
        {showExplorer ? (
          <aside className="ide-explorer-pane" aria-label="Explorer">
            <Explorer route={route} embedded />
          </aside>
        ) : null}

        {showCenter ? (
          <section ref={centerRef} className="ide-center-pane" aria-label="Editor and terminal">
            {showEditor ? (
              <div className="ide-editor-pane">
                {fileTabs.length > 0 ? (
                  <div className="ide-tabbar" role="tablist" aria-label="Open files">
                    {fileTabs.map((tab) => {
                      const info = fileTabInfo(tab);
                      const selected = tab === activeFileTab;
                      return (
                        <div
                          key={tab}
                          className="ide-tab"
                          data-active={selected || undefined}
                        >
                          <button
                            type="button"
                            role="tab"
                            className="ide-tab-btn"
                            aria-selected={selected}
                            title={info.title}
                            onClick={() => openPanelTab(tab)}
                          >
                            {info.label}
                          </button>
                          <button
                            type="button"
                            className="ide-tab-close"
                            aria-label={`Close ${info.label}`}
                            onClick={() => closePanelTab(tab)}
                          >
                            <X size={12} aria-hidden />
                          </button>
                        </div>
                      );
                    })}
                  </div>
                ) : null}
                <div className="ide-editor-body">
                  {activeFileTab ? (
                    <FileTab key={activeFileTab} id={activeFileTab} threadId={activeThreadId} />
                  ) : (
                    <div className="ide-empty">
                      <p className="ide-empty-text">Select a file from Explorer to open it here.</p>
                    </div>
                  )}
                </div>
              </div>
            ) : null}

            {showEditor && showTerminal && !narrow ? (
              <TerminalResizer
                height={effectiveTerminalHeight}
                min={TERMINAL_MIN_HEIGHT}
                max={maxTerminalHeight}
                onResize={(next) => setTerminalHeight(next)}
                onCommit={(next) => {
                  const clamped = clampTerminalHeight(next, containerHeight || undefined);
                  setTerminalHeight(clamped);
                  writeStoredTerminalHeight(clamped);
                }}
                onReset={() => {
                  const resetHeight = clampTerminalHeight(TERMINAL_DEFAULT_HEIGHT, containerHeight || undefined);
                  setTerminalHeight(resetHeight);
                  writeStoredTerminalHeight(resetHeight);
                }}
              />
            ) : null}

            {showTerminal ? (
              <section
                className="ide-terminal-pane"
                aria-label="Terminal"
                style={!narrow ? { flexBasis: `${effectiveTerminalHeight}px`, height: `${effectiveTerminalHeight}px` } : undefined}
              >
                {activeThreadId ? (
                  <TerminalDrawerBody
                    threadId={activeThreadId}
                    embedded
                    paneHeight={narrow ? undefined : effectiveTerminalHeight}
                    onClose={() => {
                      if (narrow) setNarrowPane("editor");
                      else setTerminalOpen(false);
                    }}
                  />
                ) : (
                  <div className="ide-empty">
                    <p className="ide-empty-text">Open a thread to start an integrated terminal.</p>
                  </div>
                )}
              </section>
            ) : null}
          </section>
        ) : null}

        <div
          className="ide-thread-pane"
          data-ide-thread-hidden={active && !showThread ? "true" : undefined}
        >
          {children}
        </div>
      </div>
    </div>
  );
}
