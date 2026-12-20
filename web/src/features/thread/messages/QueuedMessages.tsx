import "./queueEditor.css";
import { CornerDownRight, Pencil, Send, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useCommand } from "../../../product/shell/shortcuts";
import { api, ignoreStaleConflict } from "../api";
import { steerWithMark } from "../../../product/state/steerMarks";
import { isCrewWakePrompt } from "../../../product/timeline/botResult";
import type { QueuedMessage } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { Button, IconButton } from "../../../ui/controls";

/** Messages waiting for the current turn, each with its own way to go sooner. */
export function QueuedMessages({
  threadId,
  items,
  running,
  canSteer = false,
  heldByTask = false,
  onChange,
  side = false,
  onSaved,
  onClose,
  steeringQueue = false,
  isSteeringQueue,
  acquireSteerQueue,
  onEditingChange,
}: {
  threadId: string;
  items: QueuedMessage[];
  running: boolean;
  /** True only when the thread's engine advertises mid-turn steering (`capabilities.steer`). */
  canSteer?: boolean;
  /** True when the session view shows the thread's task held needs_person: the prompt cannot resume past it. */
  heldByTask?: boolean;
  onChange(): void;
  side?: boolean;
  onSaved?(saved: QueuedMessage): void;
  onClose?(): void;
  steeringQueue?: boolean;
  isSteeringQueue?: () => boolean;
  acquireSteerQueue?: () => (() => void) | null;
  onEditingChange?(editing: boolean): void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<QueuedMessage | null>(null);
  const editingRef = useRef(false);
  const [localSteering, setLocalSteering] = useState(false);
  const localSteeringRef = useRef(false);
  const steering = Boolean(steeringQueue || localSteering);
  const steeringNow = () => Boolean(isSteeringQueue?.() || steeringQueue || localSteeringRef.current);

  const setEditingState = (next: QueuedMessage | null) => {
    editingRef.current = next !== null;
    setEditing(next);
    onEditingChange?.(next !== null);
  };

  useEffect(
    () => () => {
      editingRef.current = false;
      onEditingChange?.(false);
    },
    [onEditingChange],
  );

  useCommand("thread.editQueuedMessage", () => {
    const last = items.findLast((item) => !isCrewWakePrompt(item.prompt));
    if (side || editingRef.current || editing || steeringNow() || !last) return false;
    setEditingState(last);
  });

  useEffect(() => setError(null), [items.length]);

  const act = (work: Promise<unknown>) => {
    setError(null);
    work.then(onChange, (failure: unknown) => setError(toFailure(failure).message));
  };

  if (items.length === 0 && !editing) return null;
  const waiting = items.some((item) => item.id === editing?.id);
  const held = items.some((item) => item.held);
  return (
    <div className="queue" aria-label="Queued messages">
      <span className="queue-label">{running ? "Queued · sends when this turn ends" : "Queued"}</span>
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
      {items.map((item) =>
        item.id === editing?.id ? null :
        isCrewWakePrompt(item.prompt) ? (
          <div key={item.id} className="queue-row">
            <span className="queue-text muted">Bot results queued for Chief of Staff</span>
            <IconButton label="Remove queued bot results" onClick={() => act(api.removeQueued(item.id))}>
              <X size={14} aria-hidden />
            </IconButton>
          </div>
        ) : (
          <div key={item.id} className="queue-row">
            <span className="queue-text">{item.prompt}</span>
            <div className="queue-actions">
              {running && canSteer && item.attachment_ids.length === 0 ? (
                <IconButton
                  label={`Add to the running turn: ${item.prompt}`}
                  disabled={Boolean(editing) || steering}
                  onClick={() => {
                    if (editingRef.current || editing || steeringNow()) return;
                    const releaseParent = acquireSteerQueue ? acquireSteerQueue() : () => undefined;
                    if (!releaseParent) return;
                    localSteeringRef.current = true;
                    setLocalSteering(true);
                    act(
                      steerWithMark(threadId, item.prompt)
                        .then((result) => {
                          if (result.state === "delivered") {
                            return ignoreStaleConflict(api.removeQueued(item.id, item.prompt));
                          }
                          if (result.state === "queued" && result.queued_message_id && result.queued_message_id !== item.id) {
                            return api.removeQueued(result.queued_message_id);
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
                disabled={Boolean(editing) || steering}
                onClick={() => {
                  if (editingRef.current || editing || steeringNow()) return;
                  setEditingState(item);
                }}
              >
                <Pencil size={14} aria-hidden />
              </IconButton>
              {heldByTask ? null : (
                <IconButton label={`Send now: ${item.prompt}`} onClick={() => act(api.sendQueuedNow(item.id))}>
                  <Send size={14} aria-hidden />
                </IconButton>
              )}
              <IconButton label={`Remove: ${item.prompt}`} onClick={() => act(api.removeQueued(item.id))}>
                <X size={14} aria-hidden />
              </IconButton>
            </div>
          </div>
        ),
      )}
      {held ? (
        heldByTask ? (
          <div className="queue-row" data-held-by-task="true">
            <span className="queue-text muted">Held while the task needs a person. Resume the task first; this queued prompt stays held.</span>
          </div>
        ) : (
          <div className="queue-row">
            <span className="queue-text muted">Held after the last run stopped.</span>
            <Button small onClick={() => act(api.resumeQueue(threadId))}>
              Resume
            </Button>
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
