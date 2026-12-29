import { useEffect, useLayoutEffect, useRef } from "react";
import { inDesktopApp } from "../../../api/shell";
import { isAltGraphInput, isMacClient } from "../../../lib/platform";
import type { EditorTarget } from "../CodeEditor";
import { restoreFocusAfterNarrowDismiss } from "../chrome/SessionChromeSync";
import type { CodeSession, Document, Tool } from "../session/codeSession";

export interface WorkbenchShortcutDeps {
  session: CodeSession;
  docs: readonly Document[];
  current: Document | undefined;
  currentEditable: boolean;
  diffActive: boolean;
  blocked: boolean;
  narrow: boolean;
  toolVisible: boolean;
  browserReadOnly: boolean;
  canSplit: boolean;
  activeEditor(): EditorTarget | null;
  pickTool(next: Tool): void;
  focusSidebar(next: Tool): void;
  toggleTerminal(): void;
  toggleSplit(): void;
  selectTab(path: string): void;
  close(doc: Document): void;
  save(): void;
  saveAll(): void;
  handoff(requireSelection: boolean): void;
  openPicker(kind: "file" | "command"): void;
}

/** Binds platform-aware IDE shortcuts once on window capture phase without tearing down on re-renders. */
export function useWorkbenchShortcuts(deps: WorkbenchShortcutDeps): void {
  const handleShortcut = (event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || event.keyCode === 229 || isAltGraphInput(event) ||
      document.querySelector('dialog[open], [aria-modal="true"], [hidden] .code-workspace')) return;
    const {
      session, docs, current, currentEditable, diffActive, blocked, narrow, toolVisible,
      browserReadOnly, canSplit, activeEditor, pickTool, focusSidebar, toggleTerminal,
      toggleSplit, selectTab, close, save, saveAll, handoff, openPicker,
    } = deps;
    const set = session.store.setState;
    const target = event.target;
    const inTerminal = (node: EventTarget | null) => node instanceof Element && Boolean(node.closest(".code-pty"));
    const term = inTerminal(target) || inTerminal(document.activeElement);
    const mac = isMacClient();
    const mod = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
    const ctrlOnly = event.ctrlKey && !event.metaKey && !event.altKey;
    const k = event.key.toLowerCase();

    if (k === "escape" && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
      if (!blocked) return;
      const inLocal = (node: EventTarget | null) =>
        node instanceof Element && Boolean(node.closest('.code-pty-body, .term-search, .code-pty-rename-input, [role="menu"], [data-menu-root], [data-popover-root], .cm-panel'));
      if (inLocal(target) || inLocal(document.activeElement)) return;
      set(narrow ? { tool: null, terminal: false } : { tool: null });
      restoreFocusAfterNarrowDismiss();
    } else if (ctrlOnly && !event.shiftKey && (k === "`" || event.code === "Backquote")) {
      if (browserReadOnly) return;
      toggleTerminal();
    } else if (mod && !event.altKey && !event.shiftKey && k === "j" && (mac || !term)) {
      if (browserReadOnly) return;
      toggleTerminal();
    } else if (term) {
      return;
    } else if (!inDesktopApp() && !event.metaKey && !event.ctrlKey && event.altKey && !event.shiftKey && (k === "w" || event.code === "KeyW")) {
      if (blocked) return;
      if (diffActive) set({ diff: null });
      else if (current) close(current);
      else return;
    } else if (mod && event.altKey && !event.shiftKey && (k === "s" || event.code === "KeyS")) {
      if (blocked) return;
      saveAll();
    } else if (ctrlOnly && !event.shiftKey && k === "g") {
      if (blocked || !currentEditable) return;
      activeEditor()?.run("line");
    } else if (ctrlOnly && k === "tab") {
      if (blocked || !docs.length) return;
      const index = docs.findIndex((doc) => doc === current);
      const next = docs[(index + (event.shiftKey ? -1 : 1) + docs.length) % docs.length];
      if (next) selectTab(next.file.path);
    } else if (!mod || event.altKey) {
      return;
    } else if (k === "p") {
      openPicker(event.shiftKey ? "command" : "file");
    } else if (!event.shiftKey && k === "b") {
      if (toolVisible) set({ tool: null }); else pickTool("Explorer");
    } else if (event.shiftKey && k === "e") {
      focusSidebar("Explorer");
    } else if (event.shiftKey && k === "f") {
      focusSidebar("Search");
    } else if (event.shiftKey && k === "t") {
      void session.reopenClosed();
    } else if (blocked || event.shiftKey) {
      return;
    } else if (k === "s") {
      save();
    } else if (k === "w" && diffActive) {
      set({ diff: null });
    } else if (k === "w" && current) {
      close(current);
    } else if (k === "f" && currentEditable) {
      activeEditor()?.run("find");
    } else if (k === "\\" || event.code === "Backslash") {
      if (narrow || !canSplit) return;
      toggleSplit();
    } else if (k === "l" && current && !diffActive) {
      handoff(false);
    } else {
      const digitMatch = /^([1-9])$/.exec(k) ?? /^Digit([1-9])$/.exec(event.code);
      if (!digitMatch || !docs.length) return;
      const n = Number(digitMatch[1]);
      const next = n === 9 && docs.length > 9 ? docs[docs.length - 1] : docs[n - 1];
      if (next) selectTab(next.file.path);
    }
    event.preventDefault();
    event.stopPropagation();
  };

  const shortcutRef = useRef(handleShortcut);
  useLayoutEffect(() => { shortcutRef.current = handleShortcut; });
  useEffect(() => {
    const key = (event: KeyboardEvent) => shortcutRef.current(event);
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, []);
}
