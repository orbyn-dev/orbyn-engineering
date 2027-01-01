import "./queueEditor.css";
import { ArrowDown, ArrowUp, CornerDownRight, GripVertical, Pencil, Send, X } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useCommand } from "../../../product/shell/shortcuts";
import { SESSION_TAB, useUi } from "../../../product/state/ui";
import { ApiFailure, api, ignoreStaleConflict } from "../api";
import { steerWithMark } from "../../../product/state/steerMarks";
import { isCrewChiefNudgePrompt, isCrewWakePrompt } from "../../../product/timeline/botResult";
import type { QueuedMessage } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { Button, IconButton } from "../../../ui/controls";
import { findThreadFallback, focusIfDropped, useHideFocusRestore, useListRemovalFocus } from "../focus/focusRestore";

const isMovable = (item: QueuedMessage) => !item.held && !isCrewWakePrompt(item.prompt);

export type HeldTaskStatus = "clear" | "held" | "loading" | "unavailable" | "disconnected" | "offline";

const UNCONFIRMED_HOLD_COPY: Record<
  Exclude<HeldTaskStatus, "clear" | "held">,
  { text: string; retryLabel: string | null }
> = {
  loading: {
    text: "Held after the last run stopped · checking whether a task needs attention before resuming…",
    retryLabel: null,
  },
  unavailable: {
    text: "Held · couldn't confirm whether a task needs attention. Retry before resuming.",
    retryLabel: "Retry",
  },
  disconnected: {
    text: "Held · disconnected before task status could be confirmed. Check again before resuming.",
    retryLabel: "Check again",
  },
  offline: {
    text: "Held · offline. Reconnect to confirm task status before resuming.",
    retryLabel: null,
  },
};

const isStaleConflict = (failure: unknown): boolean =>
  failure instanceof ApiFailure
    ? failure.status === 409
    : typeof failure === "object" && failure !== null && (failure as { status?: unknown }).status === 409;

function canDropRange(items: QueuedMessage[], from: number, to: number): boolean {
  if (from < 0 || to < 0 || from === to || from >= items.length || to >= items.length) return false;
  for (let i = Math.min(from, to); i <= Math.max(from, to); i += 1) {
    if (!isMovable(items[i]!)) return false;
  }
  return true;
}

const beforeIdForMove = (items: QueuedMessage[], from: number, to: number): string | null =>
  to < from ? (items[to]?.id ?? null) : (items[to + 1]?.id ?? null);

/** Messages waiting for the current turn, each with its own way to go sooner. */
export function QueuedMessages({
  threadId,
  items,
  running,
  canSteer = false,
  heldByTask = false,
  heldTaskStatus = "clear",
  heldTaskRefreshing = false,
  onRetryHeldTaskCheck,
  onInspectHeldTask,
  onChange,
  side = false,
  onSaved,
  onReordered,
  onClose,
  steeringQueue = false,
  isSteeringQueue,
  acquireSteerQueue,
  onEditingChange,
  onReorderingChange,
}: {
  threadId: string;
  items: QueuedMessage[];
  running: boolean;
  /** True only when the thread's engine advertises mid-turn steering (`capabilities.steer`). */
  canSteer?: boolean;
  /** True when the session view shows the thread's task held needs_person: the prompt cannot resume past it. */
  heldByTask?: boolean;
  /** Confirmed or uncertain state of any Crew task hold before exposing Resume / Send now. */
  heldTaskStatus?: HeldTaskStatus;
  heldTaskRefreshing?: boolean;
  onRetryHeldTaskCheck?(): void;
  onInspectHeldTask?(): void;
  onChange(): void;
  side?: boolean;
  onSaved?(saved: QueuedMessage): void;
  onReordered?(items: QueuedMessage[]): void;
  onClose?(): void;
  steeringQueue?: boolean;
  isSteeringQueue?: () => boolean;
  acquireSteerQueue?: () => (() => void) | null;
  onEditingChange?(editing: boolean): void;
  onReorderingChange?(reordering: boolean): void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [staleMessage, setStaleMessage] = useState<string | null>(null);
  const [editing, setEditing] = useState<QueuedMessage | null>(null);
  const editingRef = useRef(false);
  const [localSteering, setLocalSteering] = useState(false);
  const localSteeringRef = useRef(false);
  const [reordering, setReordering] = useState(false);
  const reorderingRef = useRef(false);
  const [draggingId, setDraggingId] = useState<string | null>(null);
  const draggingIdRef = useRef<string | null>(null);
  const [dropTargetId, setDropTargetId] = useState<string | null>(null);
  const regionRef = useRef<HTMLDivElement>(null);
  const moveButtonsRef = useRef(new Map<string, HTMLButtonElement | null>());
  const refreshBtnRef = useRef<HTMLButtonElement | null>(null);
  const heldInspectBtnRef = useRef<HTMLButtonElement | null>(null);
  const heldRetryBtnRef = useRef<HTMLButtonElement | null>(null);
  const pendingFocusRef = useRef<
    | { kind: "move"; id: string; direction: "up" | "down"; previousIds: string; restoreOnSettle?: boolean }
    | { kind: "refresh" }
    | { kind: "held-retry"; sawBusy: boolean; initialStatus: HeldTaskStatus }
    | null
  >(null);
  const steering = Boolean(steeringQueue || localSteering);
  const steeringNow = () => Boolean(isSteeringQueue?.() || steeringQueue || localSteeringRef.current);
  const itemIds = useMemo(() => items.map((item) => item.id), [items]);
  const itemsKey = itemIds.join(",");
  const held = items.some((item) => item.held);
  const effectiveHoldStatus: HeldTaskStatus = heldByTask ? "held" : heldTaskStatus;
  const holdConfirmedClear = effectiveHoldStatus === "clear";
  const removeFocus = useListRemovalFocus(itemIds, threadId);
  const staleFocus = useHideFocusRestore(!staleMessage, threadId);
  const heldFocus = useHideFocusRestore(!held, threadId);

  const setEditingState = (next: QueuedMessage | null) => {
    editingRef.current = next !== null;
    setEditing(next);
    onEditingChange?.(next !== null);
  };

  const setReorderingState = (active: boolean) => {
    reorderingRef.current = active;
    setReordering(active);
    onReorderingChange?.(active);
  };

  useEffect(
    () => () => {
      editingRef.current = false;
      onEditingChange?.(false);
      reorderingRef.current = false;
      onReorderingChange?.(false);
    },
    [onEditingChange, onReorderingChange],
  );

  useCommand("thread.editQueuedMessage", () => {
    const last = items.findLast((item) => !isCrewWakePrompt(item.prompt));
    if (side || editingRef.current || editing || steeringNow() || reorderingRef.current || !last) return false;
    setEditingState(last);
  });

  useEffect(() => { setError(null); setStaleMessage(null); }, [itemsKey]);
  useEffect(() => { pendingFocusRef.current = null; }, [threadId]);

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending || reordering) return;
    if (pending.kind === "held-retry") {
      if (heldTaskRefreshing || effectiveHoldStatus === "loading") {
        pending.sawBusy = true;
        return;
      }
      if (!pending.sawBusy && pending.initialStatus === effectiveHoldStatus) return;
      pendingFocusRef.current = null;
      const fallback =
        heldRetryBtnRef.current ??
        heldInspectBtnRef.current ??
        regionRef.current?.querySelector<HTMLElement>(".queue-list button:not(:disabled)") ??
        findThreadFallback(regionRef.current);
      focusIfDropped(fallback);
      return;
    }
    if (pending.kind === "refresh") {
      if (!staleMessage) return;
      pendingFocusRef.current = null;
      refreshBtnRef.current?.focus();
      return;
    }
    if (!pending.restoreOnSettle && itemsKey === pending.previousIds) return;
    pendingFocusRef.current = null;
    const primary = moveButtonsRef.current.get(`${pending.id}:${pending.direction}`);
    const fallback = moveButtonsRef.current.get(`${pending.id}:${pending.direction === "up" ? "down" : "up"}`);
    if (primary && !primary.disabled) primary.focus();
    else if (fallback && !fallback.disabled) fallback.focus();
  }, [itemsKey, reordering, staleMessage, error, heldTaskRefreshing, effectiveHoldStatus]);

  const act = (work: Promise<unknown>, onConflict?: () => void) => {
    setError(null);
    work.then(onChange, (failure: unknown) => {
      removeFocus.clear();
      heldFocus.clear();
      setError(toFailure(failure).message);
      if (isStaleConflict(failure)) onConflict?.();
    });
  };

  const remove = (item: QueuedMessage, index: number) => {
    if (reorderingRef.current) return;
    removeFocus.arm(item.id, index, regionRef.current);
    act(api.removeQueued(item.id, item.prompt), onChange);
  };

  const reorderItem = (fromIndex: number, toIndex: number, focusDirection?: "up" | "down") => {
    if (editingRef.current || editing || steeringNow() || reorderingRef.current) return;
    if (!canDropRange(items, fromIndex, toIndex)) return;
    const source = items[fromIndex]!;
    setReorderingState(true);
    setError(null);
    setStaleMessage(null);
    pendingFocusRef.current = focusDirection
      ? { kind: "move", id: source.id, direction: focusDirection, previousIds: itemsKey }
      : null;
    api
      .reorderQueue(threadId, source.id, beforeIdForMove(items, fromIndex, toIndex), items.map((item) => item.id))
      .then(
        (updated) => {
          if (onReordered) {
            onReordered(updated);
          } else {
            pendingFocusRef.current = null;
            onChange();
          }
        },
        (failure: unknown) => {
          if (isStaleConflict(failure)) {
            pendingFocusRef.current = { kind: "refresh" };
            setStaleMessage(toFailure(failure).message || "The queue changed. Refresh it and try again.");
          } else {
            if (pendingFocusRef.current?.kind === "move") {
              pendingFocusRef.current = { ...pendingFocusRef.current, restoreOnSettle: true };
            }
            setError(toFailure(failure).message);
          }
        },
      )
      .finally(() => { setReorderingState(false); });
  };

  const clearDrag = () => { draggingIdRef.current = null; setDraggingId(null); setDropTargetId(null); };
  const bindMoveRef = (key: string) => (node: HTMLButtonElement | null) => {
    if (node) moveButtonsRef.current.set(key, node);
    else moveButtonsRef.current.delete(key);
  };

  if (items.length === 0 && !editing) return null;
  const waiting = items.some((item) => item.id === editing?.id);
  const movableCount = items.filter(isMovable).length;
  const controlsLocked = Boolean(editing) || steering || reordering;
  return (
    <div ref={regionRef} className="queue" role="region" aria-label="Queued messages" data-queue-count={items.length}>
      <div className="queue-head">
        <span className="queue-label">{running ? "Queued · sends when this turn ends" : "Queued"}</span>
        {items.length > 0 ? (
          <span className="queue-count" data-queue-badge={items.length}>
            {running ? `Queued · ${items.length}` : held ? `${items.length} held` : items.length}
          </span>
        ) : null}
      </div>
      {staleMessage ? (
        <div className="queue-stale-banner" role="status" data-queue-stale="409">
          <span className="queue-stale-text">{staleMessage}</span>
          <Button ref={refreshBtnRef} small tone="primary" disabled={reordering} onClick={() => { staleFocus.arm(refreshBtnRef.current, regionRef.current?.querySelector<HTMLElement>(".queue-list button:not(:disabled)") ?? undefined); setStaleMessage(null); setError(null); onChange(); }}>
            Refresh order
          </Button>
        </div>
      ) : null}
      {editing && !waiting && (
        <p className="field-error" role="alert">This message is no longer queued.</p>
      )}
      {editing && (
        <QueueEditor
          item={editing}
          waiting={waiting}
          onClose={(saved) => {
            if (saved) onSaved?.(saved);
            setEditingState(null);
            onClose?.();
          }}
          onChange={onChange}
        />
      )}
      <ol className="queue-list">
      {items.map((item, index) => {
        if (item.id === editing?.id) return null;
        if (isCrewWakePrompt(item.prompt)) {
          const nudge = isCrewChiefNudgePrompt(item.prompt);
          return (
            <li key={item.id} ref={removeFocus.bind(item.id)} className="queue-row">
              <span className="queue-text muted">
                {nudge ? "Waiting for Chief of Staff update" : "Bot results queued for Chief of Staff"}
              </span>
              <IconButton
                label={nudge ? "Remove queued Chief update request" : "Remove queued bot results"}
                disabled={reordering}
                onClick={() => remove(item, index)}
              >
                <X size={14} aria-hidden />
              </IconButton>
            </li>
          );
        }
        const movable = isMovable(item) && movableCount > 1;
        const canMoveUp = movable && index > 0 && isMovable(items[index - 1]!);
        const canMoveDown = movable && index < items.length - 1 && isMovable(items[index + 1]!);
        const canDrag = movable && !controlsLocked;
        return (
          <li
            key={item.id}
            ref={removeFocus.bind(item.id)}
            className="queue-row"
            draggable={canDrag}
            data-queue-item={item.id}
            data-dragging={draggingId === item.id ? "true" : undefined}
            data-drop-target={dropTargetId === item.id ? "true" : undefined}
            onDragStart={(event) => {
              if (!canDrag) return;
              draggingIdRef.current = item.id;
              setDraggingId(item.id);
              event.dataTransfer?.setData("text/plain", item.id);
              if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
            }}
            onDragOver={(event) => {
              const fromIndex = draggingIdRef.current ? items.findIndex((entry) => entry.id === draggingIdRef.current) : -1;
              if (!canDropRange(items, fromIndex, index)) return;
              event.preventDefault();
              if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
              if (dropTargetId !== item.id) setDropTargetId(item.id);
            }}
            onDragLeave={(event) => {
              if (dropTargetId === item.id && !event.currentTarget.contains(event.relatedTarget as Node | null)) setDropTargetId(null);
            }}
            onDrop={(event) => {
              const sourceId = draggingIdRef.current ?? event.dataTransfer?.getData("text/plain") ?? null;
              clearDrag();
              const fromIndex = sourceId ? items.findIndex((entry) => entry.id === sourceId) : -1;
              if (!canDropRange(items, fromIndex, index)) return;
              event.preventDefault();
              reorderItem(fromIndex, index);
            }}
            onDragEnd={clearDrag}
          >
            {movable ? (
              <span className="queue-drag-handle" aria-hidden="true" title="Drag to reorder" data-queue-drag-handle="true">
                <GripVertical size={14} aria-hidden />
              </span>
            ) : null}
            <span className="queue-text">{item.prompt}</span>
            <div className="queue-actions">
              {movable ? (
                <>
                  <IconButton ref={bindMoveRef(`${item.id}:up`)} label={`Move up: ${item.prompt}`} title="Move up" disabled={!canMoveUp || controlsLocked} onClick={() => reorderItem(index, index - 1, "up")}>
                    <ArrowUp size={14} aria-hidden />
                  </IconButton>
                  <IconButton ref={bindMoveRef(`${item.id}:down`)} label={`Move down: ${item.prompt}`} title="Move down" disabled={!canMoveDown || controlsLocked} onClick={() => reorderItem(index, index + 1, "down")}>
                    <ArrowDown size={14} aria-hidden />
                  </IconButton>
                </>
              ) : null}
              {running && canSteer && item.attachment_ids.length === 0 ? (
                <IconButton
                  label={`Add to the running turn: ${item.prompt}`}
                  disabled={controlsLocked}
                  onClick={() => {
                    if (editingRef.current || editing || steeringNow() || reorderingRef.current) return;
                    const releaseParent = acquireSteerQueue ? acquireSteerQueue() : () => undefined;
                    if (!releaseParent) return;
                    removeFocus.arm(item.id, index, regionRef.current);
                    localSteeringRef.current = true;
                    setLocalSteering(true);
                    act(
                      steerWithMark(threadId, item.prompt)
                        .then((result) => {
                          if (result.state === "delivered") {
                            return ignoreStaleConflict(api.removeQueued(item.id, item.prompt));
                          }
                          if (result.state === "queued" && result.queued_message_id && result.queued_message_id !== item.id) {
                            return ignoreStaleConflict(api.removeQueued(result.queued_message_id, item.prompt));
                          }
                          return undefined;
                        })
                        .finally(() => {
                          localSteeringRef.current = false;
                          setLocalSteering(false);
                          releaseParent();
                        }),
                    );
                  }}
                >
                  <CornerDownRight size={14} aria-hidden />
                </IconButton>
              ) : null}
              <IconButton
                label={`Edit: ${item.prompt}`}
                disabled={controlsLocked}
                onClick={() => {
                  if (editingRef.current || editing || steeringNow() || reorderingRef.current) return;
                  setEditingState(item);
                }}
              >
                <Pencil size={14} aria-hidden />
              </IconButton>
              {holdConfirmedClear ? (
                <IconButton label={`Send now: ${item.prompt}`} disabled={reordering} onClick={() => { if (!reorderingRef.current) { removeFocus.arm(item.id, index, regionRef.current); act(api.sendQueuedNow(item.id)); } }}>
                  <Send size={14} aria-hidden />
                </IconButton>
              ) : null}
              <IconButton label={`Remove: ${item.prompt}`} disabled={reordering} onClick={() => remove(item, index)}>
                <X size={14} aria-hidden />
              </IconButton>
            </div>
          </li>
        );
      })}
      </ol>
      {held ? (
        effectiveHoldStatus === "held" ? (
          <div key="held" className="queue-row" data-held-by-task="true">
            <span className="queue-text muted">Held while the task needs a person. Resume the task first; this queued prompt stays held.</span>
            <Button
              ref={heldInspectBtnRef}
              small
              disabled={reordering}
              onClick={() => (onInspectHeldTask ? onInspectHeldTask() : useUi.getState().openPanelTab(SESSION_TAB))}
            >
              Inspect held task
            </Button>
          </div>
        ) : effectiveHoldStatus === "clear" ? (
          <div key="clear" className="queue-row">
            <span className="queue-text muted">Held after the last run stopped.</span>
            <Button small disabled={reordering} onClick={() => { if (!reorderingRef.current) { heldFocus.arm(regionRef.current, regionRef.current?.querySelector<HTMLElement>(".queue-list button:not(:disabled)") ?? undefined); act(api.resumeQueue(threadId)); } }}>
              Resume
            </Button>
          </div>
        ) : (
          <div key={effectiveHoldStatus} className="queue-row" role="status" data-held-task-status={effectiveHoldStatus}>
            <span className="queue-text muted">{UNCONFIRMED_HOLD_COPY[effectiveHoldStatus].text}</span>
            {UNCONFIRMED_HOLD_COPY[effectiveHoldStatus].retryLabel && onRetryHeldTaskCheck ? (
              <Button
                ref={heldRetryBtnRef}
                small
                busy={heldTaskRefreshing}
                disabled={reordering || heldTaskRefreshing}
                onClick={() => {
                  if (document.activeElement === heldRetryBtnRef.current) {
                    pendingFocusRef.current = { kind: "held-retry", sawBusy: false, initialStatus: effectiveHoldStatus };
                  }
                  onRetryHeldTaskCheck();
                }}
              >
                {UNCONFIRMED_HOLD_COPY[effectiveHoldStatus].retryLabel}
              </Button>
            ) : null}
          </div>
        )
      ) : null}
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

function QueueEditor({ item, waiting, onClose, onChange }: {
  item: QueuedMessage;
  waiting: boolean;
  onClose(saved?: QueuedMessage): void;
  onChange(): void;
}) {
  const [text, setText] = useState(item.prompt);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // A dispatch or navigation can change the queue while PATCH is in flight.
  const close = useRef<typeof onClose | null>(null);
  useLayoutEffect(() => {
    close.current = onClose;
    return () => { close.current = null; };
  }, [onClose]);

  async function save() {
    setSaving(true);
    setError(null);
    try {
      const saved = await api.editQueued(item.id, text, item.prompt);
      close.current?.(saved);
    } catch (failure) {
      setError(toFailure(failure).message);
      setSaving(false);
    }
    if (close.current) onChange();
  }

  return (
    <div
      className="queue-row"
      onKeyDown={(event) => {
        // The surrounding composer also binds send and stash shortcuts.
        if (event.key === "Escape") {
          event.stopPropagation();
          if (!saving && !event.nativeEvent.isComposing) onClose();
        } else if ((event.ctrlKey || event.metaKey) && (event.key === "Enter" || event.key.toLowerCase() === "s")) {
          event.preventDefault();
          event.stopPropagation();
        }
      }}
    >
      <textarea
        aria-label="Edit queued message"
        autoFocus
        rows={2}
        value={text}
        readOnly={saving}
        onChange={(event) => setText(event.target.value)}
      />
      {waiting && error && <p className="field-error" role="alert">{error}</p>}
      <div className="queue-actions">
        <Button small disabled={saving} onClick={() => onClose()}>Cancel</Button>
        <Button small busy={saving} disabled={!waiting || !text.trim()} onClick={() => void save()}>Save</Button>
      </div>
    </div>
  );
}
