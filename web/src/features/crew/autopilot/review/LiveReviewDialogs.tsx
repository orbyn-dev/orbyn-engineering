import { useEffect, useId, useState } from "react";
import { toFailure } from "../../../../lib/useAsync";
import { Button } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import type { AutopilotAnswered } from "../../../../generated/AutopilotAnswered";
import { needsApi } from "../../needsyou/api";
import { Box } from "./Parts";
import type { QueueEntry } from "./model";

/** The longest comment the service takes. */
export const COMMENT_MAX = 2000;

/** What a dialog hands back when the service took the answer. */
export type Sent = (answered: AutopilotAnswered) => void;

/** How long the text rests before the brief is asked for, so typing does not send a read per key. */
const PREVIEW_DELAY_MS = 350;

type Preview = { status: "idle" } | { status: "loading" } | { status: "failed"; message: string } | { status: "ready"; outcome: string | null; stopWhen: string[] };

const asText = (value: unknown): string | null => (typeof value === "string" && value.trim() !== "" ? value.trim() : null);

/** The outcome and the stop conditions of the brief the service wrote; any other field of the brief is not drawn. */
function readBrief(brief: unknown): { outcome: string | null; stopWhen: string[] } {
  const object = brief !== null && typeof brief === "object" && !Array.isArray(brief) ? (brief as Record<string, unknown>) : {};
  const stop = Array.isArray(object.stop_when) ? object.stop_when.flatMap((one) => asText(one) ?? []) : [];
  return { outcome: asText(object.outcome), stopWhen: stop };
}

/**
 * The brief Crew will write from the text so far, asked of the service's read-only comment preview (`review-comment`). The text
 * is the dialog's own state and is never touched here: a preview that is loading or failed leaves the draft and the send as they are.
 */
function usePreview(entry: QueueEntry, text: string): { preview: Preview; retry(): void } {
  const [preview, setPreview] = useState<Preview>({ status: "idle" });
  const [again, setAgain] = useState(0);
  const body = text.trim();
  const commit = entry.mergeCommit;
  const id = entry.id;
  useEffect(() => {
    if (body.length === 0 || body.length > COMMENT_MAX || commit === undefined) {
      setPreview({ status: "idle" });
      return;
    }
    const abort = new AbortController();
    setPreview({ status: "loading" });
    const timer = setTimeout(() => {
      needsApi
        .commentPreview(id, { merge_commit: commit, text: body }, abort.signal)
        .then((read) => setPreview({ status: "ready", ...readBrief(read.brief) }))
        .catch((failure: unknown) => {
          if (!abort.signal.aborted) setPreview({ status: "failed", message: toFailure(failure).message });
        });
    }, PREVIEW_DELAY_MS);
    return () => {
      clearTimeout(timer);
      abort.abort();
    };
  }, [id, commit, body, again]);
  return { preview, retry: () => setAgain((count) => count + 1) };
}

function BriefBox({ preview, retry }: { preview: Preview; retry(): void }) {
  return (
    <Box heading="The brief Crew will write">
      {preview.status === "idle" ? <p className="crew-health">Write what should change and the brief appears here.</p> : null}
      {preview.status === "loading" ? <p className="crew-health" role="status">Writing the brief</p> : null}
      {preview.status === "failed" ? (
        <>
          <p className="field-error" role="alert">
            Can’t write the brief yet. {preview.message}
          </p>
          <Button small onClick={retry}>
            Try again
          </Button>
        </>
      ) : null}
      {preview.status === "ready" ? (
        <>
          <p>{preview.outcome ? `“${preview.outcome}”` : "The service sent a brief with no outcome."}</p>
          {preview.stopWhen.length > 0 ? <p className="crew-health">Stops when: {preview.stopWhen.join(" ")}</p> : null}
          <p className="crew-health">Crew writes the same brief when you send it. To change it, change the comment above.</p>
        </>
      ) : null}
    </Box>
  );
}

/**
 * The comment on one merge, on the service's own answer (`review-comment`): the text becomes a fix brief and is proven like any
 * other change. A refused answer stays in the dialog with the service's sentence and the text kept, so it can be sent again.
 */
export function LiveCommentDialog({ entry, onClose, onSent }: { entry: QueueEntry; onClose(): void; onSent: Sent }) {
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const field = useId();
  const { preview, retry } = usePreview(entry, text);
  const ready = text.trim().length > 0 && text.length <= COMMENT_MAX && entry.mergeCommit !== undefined;
  const send = async () => {
    if (!ready || sending || entry.mergeCommit === undefined) return;
    setSending(true);
    setRefusal(null);
    try {
      onSent(await needsApi.answerReview("comment", entry.id, { merge_commit: entry.mergeCommit, text: text.trim() }));
    } catch (failure) {
      setRefusal(toFailure(failure).message);
      setSending(false);
    }
  };
  return (
    <Dialog
      title="Comment on this merge"
      className="crew-dlg"
      busy={sending}
      onClose={onClose}
      footer={
        <>
          <Button small onClick={onClose} disabled={sending}>
            Cancel
          </Button>
          <Button small tone="primary" busy={sending} disabled={!ready} onClick={() => void send()}>
            Send as a fix brief
          </Button>
        </>
      }
    >
      <p>Your comment becomes a fix brief. Crew opens a task, routes it, builds it and verifies it like any other, and the result comes back to your Review queue.</p>
      <p className="crew-health">{entry.title}</p>
      <label className="crew-field" htmlFor={field}>
        <span>What should change?</span>
        <textarea id={field} data-dialog-focus value={text} maxLength={COMMENT_MAX} rows={4} onChange={(event) => setText(event.target.value)} />
      </label>
      <BriefBox preview={preview} retry={retry} />
      {refusal ? (
        <p className="field-error" role="alert">
          {refusal}
        </p>
      ) : null}
    </Dialog>
  );
}
