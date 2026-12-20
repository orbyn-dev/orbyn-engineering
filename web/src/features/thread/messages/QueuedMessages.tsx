import { CornerDownRight, Pencil, Send, X } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../api";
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
  onEdit,
}: {
  threadId: string;
  items: QueuedMessage[];
  running: boolean;
  /** True only when the thread's engine advertises mid-turn steering (`capabilities.steer`). */
  canSteer?: boolean;
  /** True when the session view shows the thread's task held needs_person: the prompt cannot resume past it. */
  heldByTask?: boolean;
  onChange(): void;
  /** Takes the text back into the composer once it has left the queue. */
  onEdit(prompt: string): void;
}) {
  const [error, setError] = useState<string | null>(null);

  useEffect(() => setError(null), [items.length]);

  const act = (work: Promise<unknown>) => {
    setError(null);
    work.then(onChange, (failure: unknown) => setError(toFailure(failure).message));
  };

  if (items.length === 0) return null;
  const held = items.some((item) => item.held);
  return (
    <div className="queue" aria-label="Queued messages">
      <span className="queue-label">{running ? "Queued · sends when this turn ends" : "Queued"}</span>
      {items.map((item) =>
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
                  onClick={() =>
                    act(
                      steerWithMark(threadId, item.prompt).then((result) => {
                        if (result.state === "delivered") return api.removeQueued(item.id);
                        if (result.state === "queued" && result.queued_message_id && result.queued_message_id !== item.id) {
                          return api.removeQueued(result.queued_message_id);
                        }
                        return undefined;
                      }),
                    )
                  }
                >
                  <CornerDownRight size={14} aria-hidden />
                </IconButton>
              ) : null}
              <IconButton
                label={`Edit: ${item.prompt}`}
                onClick={() => act(api.removeQueued(item.id).then(() => onEdit(item.prompt)))}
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
