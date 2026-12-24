import { useEffect, useLayoutEffect, useRef } from "react";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags } from "@lezer/highlight";
import { basicSetup } from "codemirror";
import { Annotation, Compartment, EditorState, Transaction, type Extension } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { indentWithTab } from "@codemirror/commands";
import { gotoLine, openSearchPanel } from "@codemirror/search";
import {
  applyLineEndingChanges,
  createLineEndingState,
  normalizeLineBreaks,
  type LineEndingState,
} from "./editor/lineEndings";
import type { FocusRequest } from "./tools/useExplorerOpen";
import type { CodeSession, Document, Point } from "./session/codeSession";

export type EditorCommand = "find" | "line" | "focus";
export type EditorTarget = { run(command: EditorCommand): void; selection(): { line: number; end: number; text: string } | null };

const syntax = async (path: string): Promise<Extension> => {
  const ext = path.split(".").pop()?.toLowerCase();
  switch (ext) {
    case "ts": case "tsx": case "js": case "jsx": case "mjs": case "cjs":
      return (await import("@codemirror/lang-javascript")).javascript({ typescript: ext.startsWith("t"), jsx: ext.endsWith("x") });
    case "rs": return (await import("@codemirror/lang-rust")).rust();
    case "css": return (await import("@codemirror/lang-css")).css();
    case "html": return (await import("@codemirror/lang-html")).html();
    case "md": return (await import("@codemirror/lang-markdown")).markdown();
    case "json": return (await import("@codemirror/lang-json")).json();
    case "py": return (await import("@codemirror/lang-python")).python();
    default: return [];
  }
};

interface Snapshot { state: EditorState; eol: LineEndingState; top: number; left: number }
const sessions = new WeakMap<CodeSession, Map<string, Snapshot>>();
const externalSync = Annotation.define<boolean>();

export const editorHighlightStyle = HighlightStyle.define([
  { tag: [tags.comment, tags.lineComment, tags.blockComment, tags.docComment], color: "var(--code-comment)", fontStyle: "italic" },
  { tag: [tags.string, tags.docString, tags.character, tags.attributeValue, tags.special(tags.string)], color: "var(--code-string)" },
  { tag: [tags.number, tags.integer, tags.float, tags.bool, tags.null, tags.atom, tags.literal, tags.unit, tags.regexp, tags.escape], color: "var(--code-number)" },
  { tag: [tags.keyword, tags.controlKeyword, tags.moduleKeyword, tags.definitionKeyword, tags.operatorKeyword, tags.modifier], color: "var(--code-keyword)", fontWeight: "600" },
  { tag: [tags.typeName, tags.className, tags.namespace, tags.tagName, tags.standard(tags.tagName), tags.macroName, tags.labelName], color: "var(--code-type)" },
  {
    tag: [
      tags.function(tags.variableName),
      tags.function(tags.propertyName),
      tags.definition(tags.function(tags.variableName)),
      tags.definition(tags.function(tags.propertyName)),
      tags.standard(tags.variableName),
    ],
    color: "var(--code-function)",
  },
  { tag: [tags.propertyName, tags.definition(tags.propertyName), tags.attributeName], color: "var(--code-type)" },
  { tag: [tags.variableName, tags.definition(tags.variableName), tags.local(tags.variableName), tags.special(tags.variableName), tags.self], color: "var(--code-variable)" },
  { tag: [tags.operator, tags.punctuation, tags.bracket, tags.separator, tags.derefOperator, tags.contentSeparator], color: "var(--color-textSoft)" },
  { tag: [tags.meta, tags.processingInstruction, tags.annotation], color: "var(--code-comment)" },
  { tag: tags.inserted, color: "var(--color-green)" },
  { tag: tags.deleted, color: "var(--color-danger)" },
  { tag: tags.changed, color: "var(--color-warnText)" },
  { tag: tags.invalid, color: "var(--color-danger)", textDecoration: "underline wavy" },
  { tag: [tags.url, tags.link], color: "var(--color-blue)", textDecoration: "underline" },
  { tag: tags.heading, color: "var(--code-keyword)", fontWeight: "600" },
  { tag: tags.strong, fontWeight: "600" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
]);

const colors = syntaxHighlighting(editorHighlightStyle);

function buildEditorTheme(dark: boolean): Extension {
  const selectionFocused = dark
    ? "color-mix(in srgb, var(--color-blueSolid) 34%, transparent)"
    : "color-mix(in srgb, var(--color-blueSolid) 24%, transparent)";
  const selectionBlurred = dark
    ? "color-mix(in srgb, var(--color-text) 20%, transparent)"
    : "color-mix(in srgb, var(--color-text) 14%, transparent)";
  const searchMatch = dark
    ? "color-mix(in srgb, var(--color-amberSolid) 26%, transparent)"
    : "color-mix(in srgb, var(--color-amberSolid) 28%, transparent)";
  const searchSelected = dark
    ? "color-mix(in srgb, var(--color-amberSolid) 46%, transparent)"
    : "color-mix(in srgb, var(--color-amberSolid) 48%, transparent)";
  const bracketBg = dark
    ? "color-mix(in srgb, var(--color-blueSolid) 26%, transparent)"
    : "color-mix(in srgb, var(--color-blueSolid) 20%, transparent)";
  const bracketRing = dark
    ? "color-mix(in srgb, var(--color-blueSolid) 52%, transparent)"
    : "color-mix(in srgb, var(--color-blueSolid) 45%, transparent)";
  const selectionMatch = dark
    ? "color-mix(in srgb, var(--color-blueSolid) 20%, transparent)"
    : "color-mix(in srgb, var(--color-blueSolid) 14%, transparent)";

  return EditorView.theme({
    "&": {
      color: "var(--code-text)",
      backgroundColor: "var(--color-background)",
    },
    ".cm-content": {
      caretColor: "var(--color-text)",
    },
    ".cm-content ::selection": {
      backgroundColor: selectionFocused,
    },
    ".cm-cursor, .cm-dropCursor": {
      borderLeftColor: "var(--color-text)",
    },
    ".cm-selectionBackground": {
      backgroundColor: selectionBlurred,
    },
    "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground": {
      backgroundColor: selectionFocused,
    },
    "&.cm-focused .cm-selectionBackground": {
      backgroundColor: selectionFocused,
    },
    ".cm-selectionMatch": {
      backgroundColor: selectionMatch,
      borderRadius: "2px",
    },
    ".cm-searchMatch": {
      backgroundColor: searchMatch,
      boxShadow: "inset 0 0 0 1px color-mix(in srgb, var(--color-amberSolid) 46%, transparent)",
      borderRadius: "2px",
    },
    ".cm-searchMatch .cm-selectionMatch": {
      backgroundColor: "transparent",
    },
    ".cm-searchMatch.cm-searchMatch-selected": {
      backgroundColor: searchSelected,
      boxShadow: "inset 0 0 0 1px var(--color-warn)",
    },
    "&.cm-focused .cm-matchingBracket": {
      backgroundColor: bracketBg,
      outline: `1px solid ${bracketRing}`,
      borderRadius: "2px",
    },
    "&.cm-focused .cm-nonmatchingBracket": {
      backgroundColor: "var(--color-dangerSoft)",
      outline: "1px solid var(--color-dangerBorder)",
      borderRadius: "2px",
    },
    ".cm-activeLine": {
      backgroundColor: "var(--color-sunken)",
    },
    ".cm-activeLineGutter": {
      backgroundColor: "var(--color-sunken)",
      color: "var(--color-text)",
    },
    ".cm-gutters": {
      backgroundColor: "var(--color-background)",
      border: "none",
      color: "var(--color-muted)",
      paddingInline: "6px 10px",
    },
    ".cm-foldGutter span": {
      color: "var(--color-muted)",
    },
    ".cm-foldPlaceholder": {
      backgroundColor: "var(--color-chip)",
      border: "1px solid var(--color-borderStrong)",
      color: "var(--color-muted)",
      borderRadius: "var(--radius-xs)",
      padding: "0 5px",
      margin: "0 2px",
      cursor: "pointer",
    },
    ".cm-panels": {
      backgroundColor: "var(--color-sidebar)",
      color: "var(--color-text)",
    },
    ".cm-panels.cm-panels-top": {
      borderBottom: "1px solid var(--color-border)",
    },
    ".cm-panels.cm-panels-bottom": {
      borderTop: "1px solid var(--color-border)",
    },
    ".cm-tooltip": {
      backgroundColor: "var(--surface-popover)",
      color: "var(--color-text)",
      border: "1px solid var(--color-border)",
      borderRadius: "var(--radius-md)",
      boxShadow: "var(--shadow-popover)",
      backdropFilter: "blur(18px)",
      WebkitBackdropFilter: "blur(18px)",
    },
    ".cm-tooltip-section:not(:first-child)": {
      borderTop: "1px solid var(--color-border)",
    },
    ".cm-tooltip .cm-tooltip-arrow:before": {
      borderTopColor: "var(--color-border)",
      borderBottomColor: "var(--color-border)",
    },
    ".cm-tooltip .cm-tooltip-arrow:after": {
      borderTopColor: "var(--surface-popover)",
      borderBottomColor: "var(--surface-popover)",
    },
    ".cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]": {
      backgroundColor: "var(--color-selected)",
      color: "var(--color-selectedText)",
    },
    ".cm-tooltip.cm-tooltip-autocomplete-disabled > ul > li[aria-selected]": {
      backgroundColor: "var(--color-sunken)",
      color: "var(--color-muted)",
    },
    ".cm-specialChar": {
      color: "var(--color-danger)",
    },
    ".cm-placeholder": {
      color: "var(--color-muted)",
    },
  }, { dark });
}

const lightEditorTheme = buildEditorTheme(false);
const darkEditorTheme = buildEditorTheme(true);
const isDarkTheme = () => typeof document !== "undefined" && document.documentElement.dataset.theme === "dark";
const editorThemeFor = (dark: boolean) => (dark ? darkEditorTheme : lightEditorTheme);

const mode = new Compartment();
const language = new Compartment();
const listener = new Compartment();
const themeCompartment = new Compartment();
const readMode = (locked: boolean) => [EditorState.readOnly.of(locked), EditorView.editable.of(!locked)];

type Props = {
  focusRequest?: FocusRequest;
  session: CodeSession;
  doc: Document;
  locked: boolean;
  onFocus(target: EditorTarget, path: string, point: Point): void;
  onUnmount?(target: EditorTarget, path: string): void;
};

export function CodeEditor({ session, doc, locked, onFocus, onUnmount, focusRequest }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<EditorView | null>(null);
  // The session already owns this string. Track per-line EOLs so edits preserve mixed CRLF/LF/CR accurately.
  const eolState = useRef<LineEndingState | null>(null);
  const imeActive = useRef(false);
  const pendingExternalText = useRef<string | null>(null);
  const path = doc.file.path;
  const focus = useRef(onFocus);
  const unmount = useRef(onUnmount);
  useLayoutEffect(() => {
    focus.current = onFocus;
    unmount.current = onUnmount;
  });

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
    const state = restored?.state ?? EditorState.create({
      doc: current.text,
      extensions: [
        basicSetup,
        colors,
        themeCompartment.of(editorThemeFor(activeDark)),
        keymap.of([indentWithTab]),
        language.of([]),
        listener.of([]),
        mode.of(readMode(true)),
        EditorState.tabSize.of(2),
        EditorView.contentAttributes.of({ "aria-label": path, spellcheck: "false", tabindex: "0" }),
      ],
    });
    const view = new EditorView({ parent: mount, state });
    let destroyed = false;
    editor.current = view;
    eolState.current = initialEol;
    imeActive.current = false;
    pendingExternalText.current = null;
    const target: EditorTarget = {
      run(command) {
        if (destroyed || editor.current !== view) return;
        view.focus();
        if (command === "find") openSearchPanel(view);
        if (command === "line") gotoLine(view);
      },
      selection() {
        if (destroyed || editor.current !== view) return null;
        const { from, to, empty } = view.state.selection.main;
        if (empty) return null;
        return { line: view.state.doc.lineAt(from).number, end: view.state.doc.lineAt(to).number, text: view.state.sliceDoc(from, Math.min(to, from + 4096)) };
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
        // CodeMirror can keep `view.composing` true briefly after `compositionend`; retry with a bound.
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
    const onCompositionStart = () => {
      imeActive.current = true;
      cancelFlushTimer();
    };
    const onCompositionEnd = () => {
      imeActive.current = false;
      flushDeferredExternal();
    };
    const onImeKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) imeActive.current = true;
    };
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
        ...(restored ? [themeCompartment.reconfigure(editorThemeFor(activeDark))] : []),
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
    void syntax(path).then(extension => {
      if (!destroyed && editor.current === view) view.dispatch({ effects: language.reconfigure(extension) });
    }).catch(() => undefined);
    return () => {
      destroyed = true;
      cancelFlushTimer();
      imeActive.current = false;
      pendingExternalText.current = null;
      contentDom.removeEventListener("compositionstart", onCompositionStart);
      contentDom.removeEventListener("compositionend", onCompositionEnd);
      contentDom.removeEventListener("keydown", onImeKeyDown);
      contentDom.removeEventListener("keyup", onImeKeyUp);
      contentDom.removeEventListener("blur", onImeBlur);
      themeObserver?.disconnect();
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
  }, [session, path]);
  useLayoutEffect(() => {
    editor.current?.dispatch({ effects: mode.reconfigure(readMode(locked)) });
  }, [locked, path]);
  useEffect(() => {
    const view = editor.current;
    if (!view || focusRequest?.path !== path) return;
    // Strict Mode recreates the view during mount. Only the surviving view can
    // consume the one-shot request, after the editor mode has been configured.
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
    const line = view.state.doc.line(Math.max(1, Math.min(doc.jump.line, view.state.doc.lines)));
    const anchor = Math.min(line.to, line.from + Math.max(0, doc.jump.column - 1));
    view.dispatch({ selection: { anchor }, scrollIntoView: true });
    const claim = doc.jump.claimFocus;
    const allowed = claim ? claim() : document.activeElement === document.body;
    if (allowed && !doc.jump.restored && session.store.getState().active === path && !view.dom.closest("[inert], [hidden]") &&
        !document.querySelector("dialog[open], [role=dialog]")) {
      view.focus();
      if (claim && view.hasFocus) {
        // The route's late focus handoff respects this marker until the user leaves the editor.
        const input = view.contentDOM;
        input.setAttribute("data-focus-kept", "true");
        input.addEventListener("blur", () => input.removeAttribute("data-focus-kept"), { once: true });
      }
    }
    session.update(path, { jump: undefined });
  }, [doc.jump, path, session]);
  return <div className="code-editor" ref={host} />;
}
