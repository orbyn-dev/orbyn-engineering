import { isCrewTaskId, routeHref } from "../../../../product/state/route";
import { Button, LinkButton } from "../../../../ui/controls";
import { Act, RiskChip, Tag } from "./Parts";
import type { QueueEntry } from "./model";

const HELD = "Another answer is being saved";

export type OpenDialog = "comment" | "revert";

/** The link to the revert's own task when the read names one (a forge merge is reverted through a corrective task); a revert made on the branch has no page, so none is drawn. */
function OpenRevert({ taskId, title }: { taskId: string | undefined; title: string }) {
  if (taskId === undefined || !isCrewTaskId(taskId)) return null;
  return (
    <LinkButton small tone="primary" aria-label={`Open the revert: ${title}`} href={routeHref({ name: "crew", tab: "flow", task: taskId })}>
      Open the revert
    </LinkButton>
  );
}

/**
 * One merge in the Review queue. The title opens the item; Comment and Revert open the same item with
 * their dialog, and only that dialog's confirm can act. "Looks good" is a write and stays guarded.
 */
export function ReviewCard({
  entry,
  onOpen,
  onAnswer,
  onLooksGood,
  onProposeCheck,
  answering,
}: {
  entry: QueueEntry;
  /** Absent where there is no page for one merge yet: the title is text and Comment and Revert are not drawn. */
  onOpen?(entry: QueueEntry, dialog?: OpenDialog): void;
  /** Draws Comment and Revert (Comment alone on a reverted card) without making the title a link: the live queue has no page for one merge. */
  onAnswer?(entry: QueueEntry, dialog: OpenDialog): void;
  onLooksGood?(entry: QueueEntry): void | Promise<void>;
  /** Opens the Propose a check dialog on a live reverted card when the entry has a valid Crew task id. */
  onProposeCheck?(entry: QueueEntry): void;
  /** An answer is on its way: Looks good waits on every card until it settles. */
  answering?: boolean;
}) {
  const classes = ["crew-apq", entry.top ? "crew-apq-top" : "", entry.state === "overdue" ? "crew-apq-od" : "", entry.state === "reverted" ? "crew-apq-rv" : ""];
  const ask = onAnswer ?? onOpen;
  const batch = entry.batchSize ? entry.batchSize : 0;
  return (
    <article
      className={classes.filter(Boolean).join(" ")}
      aria-label={`${entry.tier} risk: ${entry.title}`}
      data-review-task={entry.id}
      tabIndex={-1}
    >
      <div className="crew-apq-rt">
        <RiskChip tier={entry.tier} />
      </div>
      <div className="crew-apq-tt">
        {onOpen ? (
          <button type="button" className="crew-link" onClick={() => onOpen(entry)}>
            {entry.title}
          </button>
        ) : (
          <span className="crew-link">{entry.title}</span>
        )}
        <div className="crew-apq-m">
          {entry.meta}
          {entry.marker ? <span className="crew-mk">{entry.marker}</span> : null}
        </div>
        <div className="crew-apq-pf">
          {entry.proof.map((phrase) => (
            <span key={phrase}>{phrase}</span>
          ))}
        </div>
      </div>
      <div className="crew-apq-ac">
        {entry.state === "reverted" ? (
          <>
            {entry.revert ? <OpenRevert taskId={entry.revert.taskId} title={entry.title} /> : <Act label="Open the revert" aria-label={`Open the revert: ${entry.title}`} primary />}
            {onProposeCheck && isCrewTaskId(entry.id) ? (
              <Button small aria-label={`Propose a check: ${entry.title}`} onClick={() => onProposeCheck(entry)}>
                Propose a check
              </Button>
            ) : null}
            {/* The service refuses a comment on a reverted merge, so a live card (which carries its revert) draws none. */}
            {ask && !entry.revert ? (
              <Button small aria-label={`Comment: ${entry.title}`} onClick={() => ask(entry, "comment")}>
                Comment
              </Button>
            ) : null}
          </>
        ) : batch ? (
          <>
            <Act label={`Looks good for all ${batch}`} aria-label={`Looks good for all ${batch}: ${entry.title}`} primary onAct={onLooksGood ? () => onLooksGood(entry) : undefined} held={answering ? HELD : undefined} />
            {onOpen ? (
              <Button small aria-label={`Open the ${batch}: ${entry.title}`} onClick={() => onOpen(entry)}>
                {`Open the ${batch}`}
              </Button>
            ) : null}
          </>
        ) : (
          <>
            <Act label="Looks good" aria-label={`Looks good: ${entry.title}`} primary onAct={onLooksGood ? () => onLooksGood(entry) : undefined} held={answering ? HELD : undefined} />
            {ask ? (
              <>
                <Button small aria-label={`Comment: ${entry.title}`} onClick={() => ask(entry, "comment")}>
                  Comment
                </Button>
                <Button small aria-label={`Revert: ${entry.title}`} onClick={() => ask(entry, "revert")}>
                  Revert
                </Button>
              </>
            ) : null}
          </>
        )}
      </div>
      <div className="crew-apq-rb">
        {entry.flaky ? <Tag tone="am">Flaky</Tag> : null}
        {entry.overdueTag ? <Tag tone="hi">{entry.overdueTag}</Tag> : null}
        {entry.footer}
      </div>
    </article>
  );
}
