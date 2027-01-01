import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent,
} from "react";
import { basicSetup } from "codemirror";
import { Annotation, Compartment, EditorState, Transaction, type Extension } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { indentWithTab } from "@codemirror/commands";
import { gotoLine, openSearchPanel } from "@codemirror/search";
import { useUi } from "../../product/state/ui";
import { Button } from "../../ui/controls";
import { ContextMenu, type ContextMenuPosition } from "../../ui/native";
import {
  buildEditorMenuSections,
  checkLargeFileGuard,
  detectFileStats,
  type EditorSelectionRange,
} from "./editor/editorMenu";
import {
  buildTypographyTheme,
  editorHighlightStyle,
  editorThemeFor,
  isDarkTheme,
  jumpFlashField,
  setJumpFlashLine,
  syntaxColors,
} from "./editor/editorTheme";
import { loadSyntaxExtension } from "./editor/extraGrammars";
import { gitGutterExtension, type GitChangeKind } from "./editor/gitGutter";
import {
  applyLineEndingChanges,
  createLineEndingState,
  normalizeLineBreaks,
  type LineEndingState,
} from "./editor/lineEndings";
import type { FocusRequest } from "./tools/useExplorerOpen";
import type { CodeSession, Document, Point } from "./session/codeSession";
import "./editor/ideEditor.css";

export { editorHighlightStyle };
export type EditorCommand = "find" | "replace" | "line" | "focus";
export type EditorTarget = { run(command: EditorCommand): void; selection(): EditorSelectionRange | null };

interface Snapshot { state: EditorState; eol: LineEndingState; top: number; left: number }
const sessions = new WeakMap<CodeSession, Map<string, Snapshot>>();
const externalSync = Annotation.define<boolean>();

const mode = new Compartment();
const language = new Compartment();
const listener = new Compartment();
const themeCompartment = new Compartment();
const typographyCompartment = new Compartment();
const wrapCompartment = new Compartment();
const tabSizeCompartment = new Compartment();
const gitGutterCompartment = new Compartment();
const readMode = (locked: boolean) => [EditorState.readOnly.of(locked), EditorView.editable.of(!locked)];

type Props = {
  focusRequest?: FocusRequest;
  session: CodeSession;
  doc: Document;
  locked: boolean;
  cwd?: string;
  gitMarks?: ReadonlyMap<number, GitChangeKind>;
  onRevealInFinder?(path: string): void;
  onSendSelection?(selection: EditorSelectionRange): void;
  onFocus(target: EditorTarget, path: string, point: Point): void;
  onUnmount?(target: EditorTarget, path: string): void;
};

export function CodeEditor({
  session,
  doc,
  locked,
  cwd,
  gitMarks,
  onRevealInFinder,
  onSendSelection,
  onFocus,
  onUnmount,
  focusRequest,
}: Props) {
  const host = useRef<HTMLDivElement>(null);
  const contentDomRef = useRef<HTMLElement | null>(null);
  const editor = useRef<EditorView | null>(null);
  const eolState = useRef<LineEndingState | null>(null);
  const imeActive = useRef(false);
  const pendingExternalText = useRef<string | null>(null);
  const jumpFlashTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const jumpFocusTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const path = doc.file.path;
  const focus = useRef(onFocus);
  const unmount = useRef(onUnmount);
  const lockedRef = useRef(locked);
  const docReadOnlyRef = useRef(doc.file.read_only);
  const pathRef = useRef(path);
  const sessionRef = useRef(session);
  useLayoutEffect(() => {
    focus.current = onFocus;
    unmount.current = onUnmount;
    lockedRef.current = locked;
    docReadOnlyRef.current = doc.file.read_only;
    pathRef.current = path;
    sessionRef.current = session;
  });

  const codeFont = useUi((state) => state.typography.codeFont);
  const codeSize = useUi((state) => state.typography.codeSize);
  const wordWrap = useUi((state) => state.wordWrap);

  const [guard, setGuard] = useState(() => checkLargeFileGuard(doc.text, Number(doc.file.size) || undefined));
  const [forceHighlight, setForceHighlight] = useState(false);
  const [menu, setMenu] = useState<ContextMenuPosition | null>(null);

  const prevFileKey = useRef(`${path}:${doc.file.revision}`);
  useEffect(() => {
    const nextKey = `${path}:${doc.file.revision}`;
    if (nextKey !== prevFileKey.current) {
      prevFileKey.current = nextKey;
      setGuard(checkLargeFileGuard(doc.text, Number(doc.file.size) || undefined));
      setForceHighlight(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- re-evaluate guard only on path/revision switch.
  }, [path, doc.file.revision, doc.file.size]);

  const syntaxPaused = guard.guarded && !forceHighlight;
  const tabSize = useMemo(() => detectFileStats(doc.text).tabSize, [doc.text]);

  function applyExternalText(view: EditorView, nextText: string) {
    if (!eolState.current || nextText === eolState.current.text || nextText !== session.find(path)?.text) return;
    if (view.composing || imeActive.current) {
      pendingExternalText.current = nextText;
      return;
    }
    pendingExternalText.current = null;
    eolState.current = createLineEndingState(nextText);
    const normalized = normalizeLineBreaks(nextText);
    if (normalized !== view.state.doc.toString()) {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: normalized },
        annotations: [externalSync.of(true), Transaction.addToHistory.of(false)],
      });
    }
  }

  useLayoutEffect(() => {
    setMenu(null);
    const mount = host.current;
    const current = session.find(path);
    if (!mount || !current) return;
    let cache = sessions.get(session);
    if (!cache) {
      cache = new Map<string, Snapshot>();
      sessions.set(session, cache);
      const sessionCache = cache;
      session.onTabClosed((closedPath) => {
        if (closedPath === null) sessionCache.clear();
        else sessionCache.delete(closedPath);
      });
    }
    const prior = cache.get(path);
    const restored = prior && prior.eol.text === current.text ? prior : undefined;
    let activeDark = isDarkTheme();
    const initialEol = restored?.eol ?? createLineEndingState(current.text);
    const ui = useUi.getState();
    const initialGuard = checkLargeFileGuard(current.text, Number(current.file.size) || undefined);
    const initialStats = detectFileStats(current.text);
    const state = restored?.state ?? EditorState.create({
      doc: current.text,
      extensions: [
        basicSetup,
        syntaxColors,
        jumpFlashField,
        themeCompartment.of(editorThemeFor(activeDark)),
        typographyCompartment.of(buildTypographyTheme(ui.typography.codeFont, ui.typography.codeSize)),
        wrapCompartment.of(ui.wordWrap && !initialGuard.guarded ? EditorView.lineWrapping : []),
        tabSizeCompartment.of(EditorState.tabSize.of(initialStats.tabSize)),
        gitGutterCompartment.of(gitGutterExtension(gitMarks)),
        keymap.of([indentWithTab]),
        language.of([]),
        listener.of([]),
        mode.of(readMode(true)),
        EditorView.contentAttributes.of({ "aria-label": path, spellcheck: "false", tabindex: "0" }),
      ],
    });
    const view = new EditorView({ parent: mount, state });
    let destroyed = false;
    editor.current = view;
    contentDomRef.current = view.contentDOM;
    eolState.current = initialEol;
    imeActive.current = false;
    pendingExternalText.current = null;
    const target: EditorTarget = {
      run(command) {
        if (destroyed || editor.current !== view) return;
        view.focus();
        if (command === "find" || command === "replace") {
          openSearchPanel(view);
          if (command === "replace") {
            const focusReplace = () => {
              if (destroyed || editor.current !== view) return;
              const input = view.dom.querySelector<HTMLInputElement>('.cm-panel.cm-search input[name="replace"]');
              if (input) {
                input.focus();
                input.select();
              }
            };
            focusReplace();
            requestAnimationFrame(focusReplace);
          }
        }
        if (command === "line") gotoLine(view);
      },
      selection() {
        if (destroyed || editor.current !== view) return null;
        const { from, to, empty } = view.state.selection.main;
        if (empty) return null;
        return {
          line: view.state.doc.lineAt(from).number,
          end: view.state.doc.lineAt(to).number,
          text: view.state.sliceDoc(from, Math.min(to, from + 4096)),
        };
      },
    };
    let flushTimer: ReturnType<typeof setTimeout> | undefined;
    const cancelFlushTimer = () => {
      if (flushTimer !== undefined) {
        clearTimeout(flushTimer);
        flushTimer = undefined;
      }
    };
    const MAX_IME_FLUSH_RETRIES = 8;
    const tryFlushDeferredExternal = (attempt = 0) => {
      if (destroyed || editor.current !== view || pendingExternalText.current === null) return;
      if (view.composing || imeActive.current) {
        if (attempt < MAX_IME_FLUSH_RETRIES) {
          cancelFlushTimer();
          flushTimer = setTimeout(() => {
            flushTimer = undefined;
            tryFlushDeferredExternal(attempt + 1);
          }, 16);
        }
        return;
      }
      const deferred = pendingExternalText.current;
      pendingExternalText.current = null;
      if (eolState.current && deferred !== eolState.current.text && deferred === session.find(path)?.text) {
        eolState.current = createLineEndingState(deferred);
        const normalized = normalizeLineBreaks(deferred);
        if (normalized !== view.state.doc.toString()) {
          view.dispatch({
            changes: { from: 0, to: view.state.doc.length, insert: normalized },
            annotations: [externalSync.of(true), Transaction.addToHistory.of(false)],
          });
        }
      }
    };
    const flushDeferredExternal = () => {
      queueMicrotask(() => tryFlushDeferredExternal(0));
    };
    const onCompositionStart = () => { imeActive.current = true; cancelFlushTimer(); };
    const onCompositionEnd = () => { imeActive.current = false; flushDeferredExternal(); };
    const onImeKeyDown = (event: KeyboardEvent) => { if (event.isComposing || event.keyCode === 229) imeActive.current = true; };
    const onImeKeyUp = (event: KeyboardEvent) => {
      if (!event.isComposing && event.keyCode !== 229 && !view.composing && imeActive.current) {
        imeActive.current = false;
        flushDeferredExternal();
      }
    };
    const onImeBlur = () => {
      imeActive.current = false;
      if (!view.composing && pendingExternalText.current !== null) flushDeferredExternal();
    };
    const contentDom = view.contentDOM;
    contentDom.addEventListener("compositionstart", onCompositionStart);
    contentDom.addEventListener("compositionend", onCompositionEnd);
    contentDom.addEventListener("keydown", onImeKeyDown);
    contentDom.addEventListener("keyup", onImeKeyUp);
    contentDom.addEventListener("blur", onImeBlur);
    function report() {
      if (destroyed || editor.current !== view) return;
      const position = view.state.selection.main.head;
      const line = view.state.doc.lineAt(position);
      focus.current(target, path, { line: line.number, column: position - line.from + 1 });
    }
    view.dispatch({
      effects: [
        ...(restored ? [
          themeCompartment.reconfigure(editorThemeFor(activeDark)),
          typographyCompartment.reconfigure(buildTypographyTheme(ui.typography.codeFont, ui.typography.codeSize)),
          wrapCompartment.reconfigure(ui.wordWrap && !initialGuard.guarded ? EditorView.lineWrapping : []),
          tabSizeCompartment.reconfigure(EditorState.tabSize.of(initialStats.tabSize)),
          gitGutterCompartment.reconfigure(gitGutterExtension(gitMarks)),
        ] : []),
        listener.reconfigure(EditorView.updateListener.of(update => {
          const userDocChanged = update.docChanged && update.transactions.some(tr => tr.docChanged && !tr.annotation(externalSync));
          if (userDocChanged && eolState.current) {
            eolState.current = applyLineEndingChanges(eolState.current, update);
            session.update(path, { text: eolState.current.text, pinned: true });
          }
          if (!update.view.composing && !imeActive.current && pendingExternalText.current !== null) {
            flushDeferredExternal();
          }
          if (view.hasFocus && (update.selectionSet || update.focusChanged || update.docChanged)) report();
          else if (update.selectionSet && session.store.getState().active === path && session.find(path)?.jump) report();
        })),
      ],
    });
    const themeObserver = typeof MutationObserver !== "undefined"
      ? new MutationObserver(() => {
        const nextDark = isDarkTheme();
        if (nextDark !== activeDark) {
          activeDark = nextDark;
          view.dispatch({ effects: themeCompartment.reconfigure(editorThemeFor(nextDark)) });
        }
      })
      : null;
    themeObserver?.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-preset"] });
    if (restored) {
      view.scrollDOM.scrollTop = restored.top;
      view.scrollDOM.scrollLeft = restored.left;
    }
    if (session.store.getState().active === path && !mount.closest("[inert]")) {
      report();
    }
    return () => {
      destroyed = true;
      cancelFlushTimer();
      clearTimeout(jumpFlashTimer.current);
      jumpFlashTimer.current = undefined;
      clearTimeout(jumpFocusTimer.current);
      jumpFocusTimer.current = undefined;
      imeActive.current = false;
      pendingExternalText.current = null;
      contentDom.removeEventListener("compositionstart", onCompositionStart);
      contentDom.removeEventListener("compositionend", onCompositionEnd);
      contentDom.removeEventListener("keydown", onImeKeyDown);
      contentDom.removeEventListener("keyup", onImeKeyUp);
      contentDom.removeEventListener("blur", onImeBlur);
      themeObserver?.disconnect();
      contentDomRef.current = null;
      editor.current = null;
      unmount.current?.(target, path);
      view.dispatch({ effects: listener.reconfigure([]) });
      if (session.find(path) && eolState.current) {
        cache.set(path, {
          state: view.state,
          eol: eolState.current,
          top: view.scrollDOM.scrollTop,
          left: view.scrollDOM.scrollLeft,
        });
      } else cache.delete(path);
      for (const key of cache.keys()) if (!session.find(key)) cache.delete(key);
      view.destroy();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- gitMarks updates through its own compartment below.
  }, [session, path]);

  useLayoutEffect(() => {
    editor.current?.dispatch({ effects: mode.reconfigure(readMode(locked)) });
  }, [locked, path]);

  useEffect(() => {
    const view = editor.current;
    if (!view) return;
    let cancelled = false;
    if (syntaxPaused) {
      view.dispatch({ effects: language.reconfigure([]) });
      return;
    }
    void loadSyntaxExtension(path).then((ext: Extension) => {
      if (!cancelled && editor.current === view) view.dispatch({ effects: language.reconfigure(ext) });
    }).catch(() => undefined);
    return () => { cancelled = true; };
  }, [path, syntaxPaused]);

  useEffect(() => {
    editor.current?.dispatch({ effects: typographyCompartment.reconfigure(buildTypographyTheme(codeFont, codeSize)) });
  }, [codeFont, codeSize, path]);

  useEffect(() => {
    editor.current?.dispatch({
      effects: wrapCompartment.reconfigure(wordWrap && !syntaxPaused ? EditorView.lineWrapping : []),
    });
  }, [wordWrap, syntaxPaused, path]);

  useEffect(() => {
    editor.current?.dispatch({ effects: tabSizeCompartment.reconfigure(EditorState.tabSize.of(tabSize)) });
  }, [tabSize, path]);

  useEffect(() => {
    editor.current?.dispatch({ effects: gitGutterCompartment.reconfigure(gitGutterExtension(gitMarks)) });
  }, [gitMarks, path]);

  useEffect(() => {
    const view = editor.current;
    if (!view || focusRequest?.path !== path) return;
    let disposed = false;
    queueMicrotask(() => {
      if (!disposed && view === editor.current && !view.dom.closest("[inert], [hidden]") && focusRequest.claim()) {
        view.focus();
      }
    });
    return () => { disposed = true; };
  }, [focusRequest, path]);

  useEffect(() => {
    const view = editor.current;
    if (view) applyExternalText(view, doc.text);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- applyExternalText only depends on refs, session and path.
  }, [doc.text, session, path]);

  useEffect(() => {
    const view = editor.current;
    if (!view || !doc.jump) return;
    const jump = doc.jump;
    let disposed = false;
    queueMicrotask(() => {
      if (disposed || editor.current !== view) return;
      const line = view.state.doc.line(Math.max(1, Math.min(jump.line, view.state.doc.lines)));
      const anchor = Math.min(line.to, line.from + Math.max(0, jump.column - 1));
      view.dispatch({
        selection: { anchor },
        scrollIntoView: true,
        ...(jump.restored ? {} : { effects: setJumpFlashLine.of(line.number) }),
      });
      if (!jump.restored) {
        clearTimeout(jumpFlashTimer.current);
        jumpFlashTimer.current = setTimeout(() => {
          if (editor.current === view) view.dispatch({ effects: setJumpFlashLine.of(null) });
        }, 1200);
      }
      const tryFocus = () => {
        if (editor.current !== view) return;
        const claim = jump.claimFocus;
        const allowed = claim ? claim() : document.activeElement === document.body;
        if (allowed && !jump.restored && session.store.getState().active === path && !view.dom.closest("[inert], [hidden]") &&
            !document.querySelector("dialog[open], [role=dialog]")) {
          view.focus();
          if (claim && view.hasFocus) {
            const input = view.contentDOM;
            input.setAttribute("data-focus-kept", "true");
            input.addEventListener("blur", () => input.removeAttribute("data-focus-kept"), { once: true });
          }
        }
      };
      clearTimeout(jumpFocusTimer.current);
      if (jump.claimFocus && document.querySelector("dialog[open], [role=dialog]")) {
        jumpFocusTimer.current = setTimeout(tryFocus, 0);
      } else {
        tryFocus();
      }
      session.update(path, { jump: undefined });
    });
    return () => { disposed = true; };
  }, [doc.jump, path, session]);

  const menuCoordsFromCaretOrHost = (): ContextMenuPosition => {
    const view = editor.current;
    const hostRect = host.current?.getBoundingClientRect();
    const caret = view?.coordsAtPos(view.state.selection.main.head);
    if (caret) {
      if (hostRect && hostRect.width > 0 && hostRect.height > 0) {
        const minX = hostRect.left + 8;
        const maxX = Math.max(minX, hostRect.right - 8);
        const minY = hostRect.top + 8;
        const maxY = Math.max(minY, hostRect.bottom - 8);
        return {
          x: Math.min(Math.max(minX, caret.left), maxX),
          y: Math.min(Math.max(minY, caret.bottom), maxY),
        };
      }
      return { x: caret.left, y: caret.bottom };
    }
    const rect = hostRect ?? contentDomRef.current?.getBoundingClientRect();
    return rect ? { x: rect.left + 8, y: rect.top + 8 } : { x: 8, y: 8 };
  };

  const handleContextMenu = (event: MouseEvent<HTMLDivElement>) => {
    if (event.target instanceof Element && event.target.closest(".cm-panels")) return;
    event.preventDefault();
    if (event.clientX || event.clientY) {
      setMenu({ x: event.clientX, y: event.clientY });
    } else {
      setMenu(menuCoordsFromCaretOrHost());
    }
  };

  const handleHostKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (
      event.defaultPrevented ||
      event.repeat ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.nativeEvent.isComposing ||
      event.keyCode === 229 ||
      editor.current?.composing ||
      imeActive.current
    ) {
      return;
    }
    if (event.target instanceof Element && event.target.closest(".cm-panels")) return;
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      event.preventDefault();
      event.stopPropagation();
      setMenu(menuCoordsFromCaretOrHost());
    }
  };

  const activeMenuView = editor.current;
  const activeMenuRevision = doc.file.revision;
  const menuSections = menu && activeMenuView
    ? buildEditorMenuSections({
      view: activeMenuView,
      path,
      cwd,
      locked,
      canMutate: () => {
        if (editor.current !== activeMenuView || imeActive.current) return false;
        if (lockedRef.current || docReadOnlyRef.current) return false;
        if (pendingExternalText.current !== null) return false;
        if (sessionRef.current !== session || pathRef.current !== path) return false;
        const liveDoc = session.find(path);
        return Boolean(
          liveDoc &&
          !liveDoc.file.read_only &&
          liveDoc.file.revision === activeMenuRevision &&
          eolState.current?.text === liveDoc.text,
        );
      },
      onRevealInFinder,
      onSendSelection,
    })
    : [];

  return (
    <div className="code-editor-shell">
      {guard.guarded && (
        <div className="code-perf-banner" role="status">
          <span>
            {syntaxPaused
              ? "Large/minified file — syntax highlighting paused for speed"
              : "Syntax highlighting enabled for large/minified file"}
          </span>
          <Button small tone="quiet" onClick={() => setForceHighlight((v) => !v)}>
            {syntaxPaused ? "Enable highlighting" : "Pause highlighting"}
          </Button>
        </div>
      )}
      <div className="code-editor" ref={host} onContextMenu={handleContextMenu} onKeyDown={handleHostKeyDown} />
      {menu && menuSections.length > 0 && (
        <ContextMenu
          open
          anchorRef={contentDomRef.current ? contentDomRef : host}
          position={menu}
          ariaLabel="Editor"
          onClose={() => setMenu(null)}
          sections={menuSections}
        />
      )}
    </div>
  );
}
