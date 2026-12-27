import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { X } from "lucide-react";
import { useStore } from "zustand";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { isMacClient } from "../../../lib/platform";
import { useLayoutWidth } from "../../../lib/useLayout";
import { useIdeMode } from "../ideModeStore";
import type { CodeSession } from "../session/codeSession";
import type { CodeCheckoutOption, CodeRepoOption } from "./chromeTypes";
import {
  activeSplitPanePath,
  readCodeEditorSelection,
  toHandoffSelection,
  type EditorSelectionSnapshot,
} from "./editorSelection";

interface SessionChromeSyncProps {
  projectId: string;
  projectName: string;
  projectPath: string;
  repoId?: string;
  repoName?: string | null;
  row: ExplorerWorktree;
  git: boolean;
  repos: readonly CodeRepoOption[];
  checkouts: readonly CodeCheckoutOption[];
  session: CodeSession;
  browserReadOnly: boolean;
  switchFolder(): void;
  selectRepo(repoId: string | undefined): void;
  selectCheckout(worktreeId: string): void;
  refreshCheckout(): void;
}

function isFocusableNarrowTarget(el: HTMLElement | null): el is HTMLElement {
  return Boolean(el && el.isConnected && !el.closest("[hidden], [inert]"));
}

export function restoreFocusAfterNarrowDismiss(): void {
  requestAnimationFrame(() => {
    const active = document.activeElement;
    if (
      active &&
      active !== document.body &&
      active !== document.documentElement &&
      active.isConnected
    ) {
      return;
    }
    const selectors = [
      ".code-editor .cm-content",
      '.code-tabs [role="tab"][aria-selected="true"]',
      '.code-tabs [role="tab"][tabindex="0"]',
      '.ide-narrow-tabs [role="tab"][aria-selected="true"]',
    ];
    for (const selector of selectors) {
      const match = Array.from(document.querySelectorAll<HTMLElement>(selector)).find(isFocusableNarrowTarget);
      if (match) {
        match.focus();
        return;
      }
    }
  });
}

function isInsideCodeEditor(event?: Event): boolean {
  if (typeof document === "undefined") return false;
  if (event?.target instanceof Element && event.target.closest(".code-workspace .code-editor")) {
    return true;
  }
  const active = document.activeElement;
  return active instanceof Element && Boolean(active.closest(".code-workspace .code-editor"));
}

export function SessionChromeSync({
  projectId,
  projectName,
  projectPath,
  repoId,
  repoName,
  row,
  git,
  repos,
  checkouts,
  session,
  browserReadOnly,
  switchFolder,
  selectRepo,
  selectCheckout,
  refreshCheckout,
}: SessionChromeSyncProps) {
  // Subscribe strictly to primitive fields so per-keystroke edits inside docs never re-render chrome or Shell.
  const tool = useStore(session.store, (state) => state.tool);
  const terminal = useStore(session.store, (state) => state.terminal);
  const active = useStore(session.store, (state) => state.active);
  const second = useStore(session.store, (state) => state.second);
  const diffActive = useStore(session.store, (state) => Boolean(state.diff));
  const layout = useLayoutWidth();
  const narrow = layout === "phone" || layout === "small";
  const ownerRef = useRef<symbol | null>(null);
  if (!ownerRef.current) ownerRef.current = Symbol("session-chrome");
  const [selection, setSelection] = useState<EditorSelectionSnapshot | null>(null);

  const terminalOpen = !browserReadOnly && terminal;
  const toolVisible = Boolean(tool && (git || tool !== "Source Control") && (!narrow || !terminalOpen));
  const splitSecond = narrow ? null : second;

  useEffect(() => {
    if (diffActive || !active) {
      setSelection(null);
      return;
    }
    const panes = { active, second: splitSecond };
    setSelection(readCodeEditorSelection(panes));
    let raf = 0;
    const sync = (event: Event) => {
      if (!isInsideCodeEditor(event)) return;
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        const next = readCodeEditorSelection(panes);
        setSelection((prev) => {
          if (!next && !prev) return prev;
          if (
            next &&
            prev &&
            next.path === prev.path &&
            next.line === prev.line &&
            next.endLine === prev.endLine &&
            next.hasSelection === prev.hasSelection &&
            next.excerpt === prev.excerpt
          ) {
            return prev;
          }
          return next;
        });
      });
    };
    document.addEventListener("selectionchange", sync);
    document.addEventListener("keyup", sync, true);
    document.addEventListener("mouseup", sync, true);
    document.addEventListener("focusin", sync, true);
    return () => {
      cancelAnimationFrame(raf);
      document.removeEventListener("selectionchange", sync);
      document.removeEventListener("keyup", sync, true);
      document.removeEventListener("mouseup", sync, true);
      document.removeEventListener("focusin", sync, true);
    };
  }, [active, splitSecond, diffActive]);

  useLayoutEffect(() => {
    const owner = ownerRef.current!;
    return () => {
      useIdeMode.getState().clearChrome(owner);
    };
  }, []);

  useLayoutEffect(() => {
    const owner = ownerRef.current!;
    const panes = { active, second: splitSecond };
    const validSelection =
      !diffActive &&
      selection &&
      (selection.path === active || (splitSecond !== null && selection.path === splitSecond))
        ? selection
        : null;
    const focusedPath = diffActive ? null : validSelection?.path ?? activeSplitPanePath(panes);
    const position = focusedPath ? session.positions.get(focusedPath) : undefined;
    const fallbackLine = validSelection?.line ?? position?.line ?? null;
    const fallbackEndLine = validSelection?.endLine ?? null;
    const fallbackExcerpt = validSelection?.excerpt ?? null;

    const dispatchQuickOpen = () => {
      const currentActive = document.activeElement;
      if (currentActive instanceof HTMLElement && currentActive.closest(".code-pty")) {
        currentActive.blur();
      }
      const mac = isMacClient();
      window.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "p",
          code: "KeyP",
          metaKey: mac,
          ctrlKey: !mac,
          bubbles: true,
          cancelable: true,
        }),
      );
    };

    useIdeMode.getState().setChrome(
      {
        projectId,
        projectName,
        projectPath,
        branch: git ? row.branch || row.head || null : null,
        repoId,
        repoName: repoName ?? null,
        worktreeId: row.id,
        worktreeName: row.name,
        isMainWorktree: row.is_main,
        repos,
        checkouts,
        explorerOpen: toolVisible,
        terminalOpen,
        browserReadOnly,
        activeFile: focusedPath
          ? {
              path: focusedPath,
              line: fallbackLine,
              endLine: fallbackEndLine,
              excerpt: fallbackExcerpt,
              repoId,
              repoName: repoName ?? (repoId ? row.name : undefined),
            }
          : null,
        switchFolder,
        selectRepo,
        selectCheckout,
        refreshCheckout,
        toggleExplorer: () => {
          const current = session.store.getState();
          const open = Boolean(
            current.tool &&
              (git || current.tool !== "Source Control") &&
              (!narrow || !(!browserReadOnly && current.terminal)),
          );
          useIdeMode.getState().setNarrowThreadActive(false);
          session.store.setState({
            tool: open ? null : "Explorer",
            ...(narrow ? { terminal: false } : {}),
          });
        },
        toggleTerminal: () => {
          if (browserReadOnly) return;
          const current = session.store.getState();
          useIdeMode.getState().setNarrowThreadActive(false);
          session.store.setState({
            terminal: !current.terminal,
            ...(narrow ? { tool: null } : {}),
          });
        },
        openExplorer: () => {
          useIdeMode.getState().setNarrowThreadActive(false);
          session.store.setState((current) => ({
            tool: current.tool ?? "Explorer",
            terminal: false,
          }));
        },
        openEditor: () => {
          useIdeMode.getState().setNarrowThreadActive(false);
          session.store.setState({ tool: null, terminal: false });
        },
        openTerminal: () => {
          if (browserReadOnly) return;
          useIdeMode.getState().setNarrowThreadActive(false);
          session.store.setState({ tool: null, terminal: true });
        },
        openQuickOpen: dispatchQuickOpen,
        readSelection: () => {
          const latest = session.store.getState();
          if (latest.diff) return null;
          const currentPanes = { active: latest.active, second: narrow ? null : latest.second };
          const live = readCodeEditorSelection(currentPanes);
          const targetPath = live?.path ?? activeSplitPanePath(currentPanes);
          if (!targetPath) return null;
          const doc = latest.docs.find((item) => item.file.path === targetPath);
          const targetLine = live?.line ?? session.positions.get(targetPath)?.line ?? null;
          const lineText =
            doc && targetLine != null
              ? doc.text.split("\n")[Math.max(0, targetLine - 1)] ?? null
              : null;
          return {
            path: targetPath,
            selection: toHandoffSelection(live, targetLine, live?.excerpt ?? lineText),
          };
        },
      },
      owner,
    );
  }, [
    projectId,
    projectName,
    projectPath,
    repoId,
    repoName,
    row,
    git,
    repos,
    checkouts,
    session,
    browserReadOnly,
    toolVisible,
    terminalOpen,
    active,
    splitSecond,
    diffActive,
    selection,
    narrow,
    switchFolder,
    selectRepo,
    selectCheckout,
    refreshCheckout,
  ]);

  if (!narrow || !toolVisible) return null;

  const dismissDrawer = () => {
    session.store.setState({ tool: null, terminal: false });
    restoreFocusAfterNarrowDismiss();
  };

  return (
    <>
      <button
        type="button"
        className="code-narrow-scrim"
        tabIndex={-1}
        aria-label="Dismiss pane"
        style={{ border: 0, padding: 0 }}
        onClick={dismissDrawer}
      />
      <button
        type="button"
        className="code-narrow-close"
        aria-label="Close pane"
        title="Return to editor"
        onClick={dismissDrawer}
      >
        <X size={16} aria-hidden />
      </button>
    </>
  );
}
