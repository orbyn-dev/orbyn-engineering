import { useId, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { flushSync } from "react-dom";
import type { Thread } from "../../../../api/types";
import { useRoute } from "../../../../product/state/route";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { Button } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import { promptEdit, promptHistory, searchPrompts } from "../input/composerInput";
import "./promptHistory.css";

type Opening = Parameters<typeof promptEdit>[0] & { direction: HTMLTextAreaElement["selectionDirection"] };

export function usePromptHistory(thread: Thread, field: RefObject<HTMLTextAreaElement | null>, draft: string) {
  const [opened, setOpened] = useState<(Opening & { hash: string }) | null>(null);
  const route = useRoute();
  const threadId = thread.id;
  const projectId = thread.project_id;
  const boundary = useRef<ReturnType<typeof promptUndoBoundary> | null>(null);
  useLayoutEffect(() => () => {
    boundary.current?.release();
    boundary.current = null;
  }, [threadId, projectId, field, route]);
  useLayoutEffect(() => {
    if (boundary.current && boundary.current.value() !== draft) boundary.current.release();
  }, [draft]);
  const current = opened && opened.hash === window.location.hash && opened.projectId === projectId && opened.threadId === threadId && opened.text === draft;
  useLayoutEffect(() => {
    if (opened && !current) setOpened(null);
  }, [current, opened]);

  function open() {
    const editor = field.current;
    if (!editor) return;
    setOpened({ hash: window.location.hash, threadId, projectId, text: draft, start: editor.selectionStart, end: editor.selectionEnd, direction: editor.selectionDirection });
  }

  function close(match?: string) {
    if (!opened || !current) return;
    const editor = field.current;
    flushSync(() => setOpened(null));
    if (opened.hash !== window.location.hash || !editor?.isConnected || editor.closest("[hidden], [inert]") || editor !== field.current || editor.value !== opened.text) return;
    editor.focus({ preventScroll: true });
    editor.setSelectionRange(opened.start, opened.end, opened.direction);
    if (!match) return;
    const text = useUi.getState().drafts[threadId] ?? "";
    const history = promptHistory(useThreadLogs.getState().logs[threadId]?.items ?? []);
    const edit = promptEdit(opened, { projectId, threadId, text }, history, match);
    if (!edit) return;
    // Native insertion keeps the whole replacement on the editor's undo stack.
    let inserted = false;
    try {
      inserted = document.execCommand?.("insertText", false, match);
    } catch {
      // Some embedded clients refuse scripted edits.
    }
    const fallback = !inserted && editor.value === text;
    if (fallback) {
      flushSync(() => useUi.getState().setDraft(threadId, edit.text));
    }
    editor.setSelectionRange(edit.caret, edit.caret);
    boundary.current?.release();
    boundary.current = promptUndoBoundary(editor, opened, edit, fallback);
  }

  return { open, dialog: current ? <PromptHistory threadId={threadId} close={close} /> : null };
}

// WebKit can undo the insertion, picker input and earlier typing in a single
// native command. Only correct extra events once the original text was reached.
function promptUndoBoundary(editor: HTMLTextAreaElement, before: Opening, after: { text: string; caret: number }, fallback: boolean) {
  let undone = false;
  let grouped = false;
  let batch: string | undefined;
  let timer: number | undefined;
  const release = () => {
    window.clearTimeout(timer);
    editor.removeEventListener("input", onInput);
    editor.removeEventListener("keydown", onKey);
  };
  // A direct draft replacement creates no native undo entry. Handle only
  // its matching shortcut until another edit or a change of owner.
  function onKey(event: KeyboardEvent) {
    if (event.isComposing || event.defaultPrevented || event.altKey || !(event.metaKey || event.ctrlKey)) return;
    const key = event.key.toLowerCase();
    const redo = key === "z" ? event.shiftKey : key === "y" && event.ctrlKey && !event.shiftKey ? true : null;
    if (redo === null || redo !== undone) return;
    const expected = undone ? before.text : after.text;
    if (editor.value !== expected || (useUi.getState().drafts[before.threadId] ?? "") !== expected) return release();
    event.preventDefault();
    event.stopPropagation();
    undone = !redo;
    flushSync(() => useUi.getState().setDraft(before.threadId, redo ? after.text : before.text));
    editor.setSelectionRange(redo ? after.caret : before.start, redo ? after.caret : before.end, redo ? undefined : before.direction);
  };
  function onInput(event: Event) {
    if (fallback) return release();
    const kind = (event as InputEvent).inputType;
    const undo = kind === "historyUndo";
    if (!undo && kind !== "historyRedo") return release();
    const target = undo ? before.text : after.text;
    if (batch === kind) grouped = true;
    else {
      if (undone === undo || (!grouped && editor.value !== target)) return release();
      undone = undo;
      batch = kind;
      window.clearTimeout(timer);
      timer = window.setTimeout(() => { batch = undefined; }, 0);
    }
    if (grouped && editor.value !== target) {
      editor.setRangeText(target, 0, editor.value.length);
      editor.setSelectionRange(undo ? before.start : after.caret, undo ? before.end : after.caret, undo ? before.direction : undefined);
    }
  }
  if (fallback) editor.addEventListener("keydown", onKey);
  editor.addEventListener("input", onInput);
  return { release, value: () => undone ? before.text : after.text };
}

function PromptHistory({ threadId, close }: { threadId: string; close(match?: string): void }) {
  const id = useId();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  // A late arrival must not move a different prompt under the active selection.
  // The accept handler rechecks membership against the current log.
  const [history] = useState(() => promptHistory(useThreadLogs.getState().logs[threadId]?.items ?? []));
  const results = useMemo(() => searchPrompts(history, query), [history, query]);
  const selected = results[index];
  const input = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    document.getElementById(id + index)?.scrollIntoView?.({ block: "nearest" });
  }, [id, index, selected]);

  return <Dialog title="Previous prompts" className="prompt-history" showClose dismissOnBackdrop onClose={() => close()}
    footer={<Button tone="primary" disabled={!selected} onClick={() => close(selected)}>Insert</Button>}>
    <input ref={input} type="search" className="field" data-dialog-focus role="combobox" aria-expanded="true"
      aria-label="Search this chat" placeholder="Search this chat" aria-controls={id}
      aria-activedescendant={selected ? id + index : undefined} value={query}
      onChange={(event) => { setQuery(event.target.value); setIndex(0); }}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        if (event.key === "Enter") {
          event.preventDefault();
          if (selected) close(selected);
        } else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
          event.preventDefault();
          setIndex(Math.max(0, Math.min(results.length - 1, index + (event.key === "ArrowUp" ? -1 : 1))));
        } else if (event.key === "Escape") {
          event.preventDefault();
          close();
        }
      }} />
    <div id={id} role="listbox" aria-label="Previous prompts">
      {results.map((text, i) => <div key={i} id={id + i} role="option" aria-selected={i === index}
        onClick={() => { setIndex(i); input.current?.focus({ preventScroll: true }); }}>{text}</div>)}
    </div>
    {!results.length && <p role="status">{history.some((text) => text.trim()) ? "No matching prompts" : "No previous prompts in this chat"}</p>}
  </Dialog>;
}
