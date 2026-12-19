import { useEffect, useLayoutEffect, useRef } from "react";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags } from "@lezer/highlight";
import { basicSetup } from "codemirror";
import { Compartment, EditorState, type ChangeSet, type Extension } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { indentWithTab } from "@codemirror/commands";
import { gotoLine, openSearchPanel } from "@codemirror/search";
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

interface Snapshot { state: EditorState; top: number; left: number }
const sessions = new WeakMap<CodeSession, Map<string, Snapshot>>();
const colors = syntaxHighlighting(HighlightStyle.define([
  { tag: tags.comment, color: "var(--code-comment)", fontStyle: "italic" },
  { tag: [tags.string, tags.regexp], color: "var(--code-string)" },
  { tag: [tags.number, tags.bool], color: "var(--code-number)" },
  { tag: tags.keyword, color: "var(--code-keyword)", fontWeight: "600" },
  { tag: tags.typeName, color: "var(--code-type)" },
  { tag: tags.function(tags.variableName), color: "var(--code-function)" },
  { tag: tags.variableName, color: "var(--code-variable)" },
]));
const mode = new Compartment();
const language = new Compartment();
const listener = new Compartment();
const readMode = (locked: boolean) => [EditorState.readOnly.of(locked), EditorView.editable.of(!locked)];

/** The edited text carved from the previous string and the transaction's changes, never serializing the whole CodeMirror tree. */
function applyChanges(previous: string, update: { changes: ChangeSet; startState: EditorState; state: EditorState }): string {
  const { doc: before, lineBreak } = { doc: update.startState.doc, lineBreak: update.state.lineBreak };
  const crlf = lineBreak === "\r\n";
  const offset = (position: number) => (crlf ? position + before.lineAt(position).number - 1 : position);
  let next = "";
  let at = 0;
  update.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
    next += previous.slice(at, offset(fromA)) + inserted.sliceString(0, inserted.length, lineBreak);
    at = offset(toA);
  });
  return next + previous.slice(at);
}

type Props = {
  focusRequest?: FocusRequest;
  session: CodeSession;
  doc: Document;
  locked: boolean;
  onFocus(target: EditorTarget, path: string, point: Point): void;
};

export function CodeEditor({ session, doc, locked, onFocus, focusRequest }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<EditorView | null>(null);
  // The session already owns this string. Reuse it when React echoes a CodeMirror edit.
  const editorText = useRef(doc.text);
  const path = doc.file.path;
  const focus = useRef(onFocus);
  useLayoutEffect(() => { focus.current = onFocus; });
  useLayoutEffect(() => {
    const mount = host.current;
    const current = session.find(path);
    if (!mount || !current) return;
    const cache = sessions.get(session) ?? new Map<string, Snapshot>();
    sessions.set(session, cache);
    const prior = cache.get(path);
    const restored = prior?.state.sliceDoc() === current.text ? prior : undefined;
    const state = restored?.state ?? EditorState.create({
      doc: current.text,
      extensions: [
        basicSetup, colors, keymap.of([indentWithTab]), language.of([]), listener.of([]),
        mode.of(readMode(true)), EditorState.tabSize.of(2),
        EditorState.lineSeparator.of(current.text.includes("\r\n") ? "\r\n" : "\n"),
        EditorView.contentAttributes.of({ "aria-label": path, spellcheck: "false", tabindex: "0" }),
      ],
    });
    const view = new EditorView({ parent: mount, state });
    editor.current = view;
    editorText.current = current.text;
    const target: EditorTarget = {
      run(command) {
        view.focus();
        if (command === "find") openSearchPanel(view);
        if (command === "line") gotoLine(view);
      },
      selection() {
        const { from, to, empty } = view.state.selection.main;
        if (empty) return null;
        return { line: view.state.doc.lineAt(from).number, end: view.state.doc.lineAt(to).number, text: view.state.sliceDoc(from, Math.min(to, from + 4096)) };
      },
    };
    function report() {
      const position = view.state.selection.main.head;
      const line = view.state.doc.lineAt(position);
      focus.current(target, path, { line: line.number, column: position - line.from + 1 });
    }
    view.dispatch({ effects: listener.reconfigure(EditorView.updateListener.of(update => {
      if (update.docChanged) {
        editorText.current = applyChanges(editorText.current, update);
        session.update(path, { text: editorText.current, pinned: true });
      }
      if (view.hasFocus && (update.selectionSet || update.focusChanged || update.docChanged)) report();
      else if (update.selectionSet && session.store.getState().active === path && session.find(path)?.jump) report();
    })) });
    if (restored) {
      view.scrollDOM.scrollTop = restored.top;
      view.scrollDOM.scrollLeft = restored.left;
    }
    if (session.store.getState().active === path && !mount.closest("[inert]")) {
      report();
    }
    void syntax(path).then(extension => {
      if (editor.current === view) view.dispatch({ effects: language.reconfigure(extension) });
    }).catch(() => undefined);
    return () => {
      editor.current = null;
      view.dispatch({ effects: listener.reconfigure([]) });
      if (session.find(path)) cache.set(path, { state: view.state, top: view.scrollDOM.scrollTop, left: view.scrollDOM.scrollLeft });
      else cache.delete(path);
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
    if (view && doc.text !== editorText.current && doc.text === session.find(path)?.text) {
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: doc.text } });
    }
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
