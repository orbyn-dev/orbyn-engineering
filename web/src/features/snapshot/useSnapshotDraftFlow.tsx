import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { useUi } from "../../product/state/ui";
import { useSnapshot } from "./runtime";
import { SnapshotButton } from "./SnapshotButton";
import type { SnapShotDraft, SnapShotTarget } from "./types";

export interface SnapshotDraftFlow {
  visible: boolean;
  capturing: boolean;
  button: ReactNode;
  cancel(): void;
  /** The target this composer registered, for a caller that needs its own chip list. */
  target: SnapShotTarget | null;
}

/**
 * Hooks one composer to the Snap Shot runtime: the button and the shortcut land in this composer, and the taken PNG goes to
 * `receive`. Only one composer registers at a time; a side chat does not.
 */
export function useSnapshotDraftFlow({
  kind,
  threadId,
  scopeKey = threadId,
  label,
  disabled = false,
  menu = false,
  receive,
  batch,
  focus,
}: {
  kind: "thread" | "draft";
  threadId: string | null;
  scopeKey?: string | null;
  label: string;
  disabled?: boolean;
  /** The composer's + menu draws the button as a menu row. */
  menu?: boolean;
  receive(draft: SnapShotDraft): Promise<void>;
  batch?: {
    field: RefObject<HTMLTextAreaElement | null>;
    draftKey: string;
    append(drafts: SnapShotDraft[]): void;
  };
  focus?(): void;
}): SnapshotDraftFlow {
  const status = useSnapshot((state) => state.status);
  const state = useSnapshot((state) => state.state);
  const capture = useSnapshot((state) => state.capture);
  const discard = useSnapshot((store) => store.discard);
  const captureFromPerson = useSnapshot((store) => store.captureFromPerson);
  const register = useSnapshot((store) => store.registerTarget);
  const shortcut = useUi((user) => user.snapshotShortcut);
  const [capturing, setCapturing] = useState(false);
  const receiveRef = useRef(receive);
  receiveRef.current = receive;
  const focusRef = useRef(focus);
  focusRef.current = focus;
  const labelRef = useRef(label);
  labelRef.current = label;

  const batchRef = useRef(batch);
  const selection = useRef<{ field: HTMLTextAreaElement; start: number; end: number; direction: HTMLTextAreaElement["selectionDirection"] } | null>(null);
  useLayoutEffect(() => {
    batchRef.current = batch;
    const saved = selection.current;
    selection.current = null;
    if (saved && saved.field === batch?.field.current) {
      saved.field.focus();
      saved.field.setSelectionRange(saved.start, saved.end, saved.direction);
    }
  });

  const target = useMemo<SnapShotTarget>(() => ({
    kind,
    scopeKey,
    get label() {
      return labelRef.current;
    },
    receive: (draft) => receiveRef.current(draft),
    get receiveBatch() {
      if (!batchRef.current) return undefined;
      return async (drafts: SnapShotDraft[], prompt: string) => {
        const destination = batchRef.current;
        const field = destination?.field.current;
        if (!destination || !field?.isConnected || field.disabled || field.readOnly || useSnapshot.getState().target !== this) {
          throw new Error("The destination composer is unavailable.");
        }
        const ui = useUi.getState();
        const previous = ui.drafts[destination.draftKey] ?? "";
        selection.current = { field, start: field.selectionStart, end: field.selectionEnd, direction: field.selectionDirection };
        destination.append(drafts);
        if (prompt.trim()) ui.setDraft(destination.draftKey, previous ? `${previous}\n${prompt}` : prompt);
        field.focus();
      };
    },
    phase: (phase) => setCapturing(phase === "capturing"),
    focus: () => focusRef.current?.(),
  }), [kind, scopeKey]);

  useLayoutEffect(() => {
    if (disabled || status !== "ready" || !state?.enabled) return;
    return register(target);
  }, [disabled, register, status, target, state?.enabled]);

  useEffect(() => {
    if (capture === null) setCapturing(false);
  }, [capture]);

  const visible = !disabled && status === "ready" && state !== null && state.enabled;
  return {
    visible,
    capturing,
    target: disabled ? null : target,
    button: visible ? (
      <SnapshotButton
        onClick={() => void captureFromPerson()}
        composerField={batch?.field}
        capturing={capturing}
        platform={state.platform}
        shortcut={shortcut}
        shortcutRegistered={state.shortcut_registered}
        threadId={threadId}
        menu={menu}
      />
    ) : null,
    cancel() {
      const id = useSnapshot.getState().capture?.id;
      if (id) void discard(id);
      setCapturing(false);
    },
  };
}
