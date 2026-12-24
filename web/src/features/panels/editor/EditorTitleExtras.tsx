import { Check, Lock } from "lucide-react";
import { useRef } from "react";
import { formatShortcut } from "../../../product/shell/shortcuts";
import { Button } from "../../../ui/controls";
import { useWorkspace } from "../../../product/state/workspace";
import { isDirty, isLocked, sessionOfTab, useEditorSessions } from "./editorSessions";

/** Pressing Save turns the button off, which would drop focus with it: return focus to this panel's own editor. */
function focusOwningEditor(anchor: HTMLElement | null) {
  if (
    document.activeElement !== document.body &&
    !anchor?.contains(document.activeElement) &&
    !document.activeElement?.closest(".ctx-title")
  ) {
    return;
  }
  const scope =
    anchor?.closest<HTMLElement>("aside, .context, .tabpanel, .panel-tab-pane, .thread-layout") ??
    anchor?.parentElement?.parentElement ??
    null;
  const target = scope?.querySelector<HTMLTextAreaElement>(".ed-ta");
  if (target && target.isConnected && !target.closest("[hidden]")) {
    target.focus();
  }
}

/**
 * What the line under the tab strip adds for an open file: Read-only when the file cannot be written here, and for an
 * editable one Unsaved and Save (with its shortcut). Save is a check beside the menu in a narrow panel.
 */
export function EditorTitleExtras({ threadId, tabId, onSave }: { /** Null with no thread open: files only read there, so there is no Save. */ threadId: string | null; tabId: string; onSave(): Promise<unknown> | void }) {
  const rootRef = useRef<HTMLSpanElement>(null);
  const cwd = useWorkspace((state) => (threadId ? (state.threads[threadId]?.cwd ?? "") : ""));
  const session = useEditorSessions((state) => (threadId ? sessionOfTab(state.sessions, threadId, cwd, tabId) : undefined));
  const locked = useEditorSessions((state) => isLocked(state.locked, threadId ?? "", tabId));
  if (locked) {
    return (
      <span className="ed-pill">
        <Lock size={12} aria-hidden />
        Read-only
      </span>
    );
  }
  if (!session) return null;
  const dirty = isDirty(session);
  return (
    <span ref={rootRef} className="ed-title-end">
      {dirty ? <span className="ed-unsaved">Unsaved</span> : null}
      <Button
        className="ed-save"
        small
        tone={dirty ? "primary" : "quiet"}
        disabled={!dirty || session.saving}
        title={`Save ${formatShortcut("mod+s")}`}
        aria-label="Save"
        onClick={() => {
          const anchor = rootRef.current;
          void Promise.resolve(onSave()).then(() => focusOwningEditor(anchor));
        }}
      >
        <span className="ed-save-text">Save</span>
        <Check className="ed-save-check" size={14} aria-hidden />
      </Button>
    </span>
  );
}
