import { useRef, useState, type ReactNode } from "react";
import { toFailure } from "../../../../lib/useAsync";
import type { AutopilotAnswered } from "../../../../generated/AutopilotAnswered";
import { needsApi } from "../../needsyou/api";
import { AddCheckDialog } from "../../runpage/AddCheckDialog";
import { Banner } from "./Banner";
import { LiveCommentDialog } from "./LiveReviewDialogs";
import { LiveRevertDialog } from "./LiveRevertDialog";
import type { OpenDialog } from "./ReviewCard";
import type { QueueEntry } from "./model";

type Outcome = { tone: "plain" | "red"; heading: string; text: string };

const short = (commit: string) => commit.slice(0, 7);

/** What the service did with a revert: the commit on the branch, the corrective pull request queued for a forge merge, or the task opened. */
function revertText(title: string, answered: AutopilotAnswered): string {
  const made = answered.revert_commits;
  if (made.length > 1) return `${title} was reverted together with ${made.length - 1} later ${made.length === 2 ? "merge" : "merges"}, in ${made.map(short).join(", ")}.`;
  if (answered.revert_commit) return `${title} was reverted in ${short(answered.revert_commit)}.`;
  if (answered.candidate && answered.base) return `${title}: a corrective pull request is queued, with ${short(answered.candidate)} on ${short(answered.base)}.`;
  return `${title}: Crew opened the revert and will verify it before main changes.`;
}

/**
 * The three answers of the Review queue (M31: `review-comment`, `review-revert`, `review-revert-dependents`, and Looks good on the
 * card), on the service's own routes. Each success reads the queue again; a refused answer is named, never dropped. Returns what the
 * queue draws: the handlers, the result line and the open dialog.
 */
export function useReviewActions(reload: () => Promise<unknown>) {
  const [dialog, setDialog] = useState<{ entry: QueueEntry; kind: OpenDialog } | null>(null);
  const [proposeEntry, setProposeEntry] = useState<QueueEntry | null>(null);
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const [answers, setAnswers] = useState(0);
  const [pending, setPending] = useState(false);
  const answering = useRef(false);

  /** An answer was taken: say so, and read the queue and the watch on main again. It leaves any open dialog alone. */
  const done = (heading: string, text: string) => {
    setAnswers((count) => count + 1);
    setOutcome({ tone: "plain", heading, text });
    void reload();
  };

  const onLooksGood = async (entry: QueueEntry) => {
    if (answering.current || entry.mergeCommit === undefined) return;
    answering.current = true;
    setPending(true);
    setOutcome(null);
    try {
      await needsApi.answerReview("looks-good", entry.id, { merge_commit: entry.mergeCommit });
      done("Looks good", `${entry.title} is marked as reviewed.`);
    } catch (failure) {
      setOutcome({ tone: "red", heading: "Looks good was not saved.", text: toFailure(failure).message });
      void reload();
    } finally {
      answering.current = false;
      setPending(false);
    }
  };

  /** A dialog's own answer was taken: that dialog closes, and no other. */
  const sent = (entry: QueueEntry, kind: OpenDialog) => (answered: AutopilotAnswered) => {
    setDialog(null);
    if (kind === "comment") done("Comment sent.", `${entry.title}: Crew opened a fix brief for it, and the result comes back to this queue.`);
    else done("Revert opened.", revertText(entry.title, answered));
  };

  const note: ReactNode = outcome ? <Banner tone={outcome.tone} heading={outcome.heading} text={outcome.text} /> : null;
  const dialogs: ReactNode = dialog ? (
    dialog.kind === "comment" ? (
      <LiveCommentDialog entry={dialog.entry} onClose={() => setDialog(null)} onSent={sent(dialog.entry, "comment")} />
    ) : (
      <LiveRevertDialog entry={dialog.entry} onClose={() => setDialog(null)} onSent={sent(dialog.entry, "revert")} />
    )
  ) : proposeEntry ? (
    <AddCheckDialog
      key={proposeEntry.id}
      taskId={proposeEntry.id}
      title="Propose a check"
      onSaved={(check) => {
        const title = proposeEntry.title;
        setProposeEntry(null);
        setOutcome({
          tone: "plain",
          heading: "Check saved",
          text: `${check.label} for ${title}. Saved · not run — the task was not re-run.`,
        });
      }}
      onClose={() => setProposeEntry(null)}
    />
  ) : null;
  return {
    note,
    dialogs,
    /** Counts the answers taken; the watch on main reads again when it moves. */
    answers,
    /** A Looks good is on its way: every card's Looks good is held until it settles. */
    pending,
    onLooksGood,
    onAnswer: (entry: QueueEntry, kind: OpenDialog) => {
      setOutcome(null);
      setProposeEntry(null);
      setDialog({ entry, kind });
    },
    onProposeCheck: (entry: QueueEntry) => {
      setOutcome(null);
      setDialog(null);
      setProposeEntry(entry);
    },
  };
}
