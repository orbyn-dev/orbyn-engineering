import { useRef, type KeyboardEvent } from "react";
import "../../../styles/thread-ask.css";
import "../../../styles/thread-panels.css";
import "../../../styles/panels/panel-surface.css";
import "../../../styles/toolcalls.css";
import "../../../styles/panelStrip.css";
import "../../../styles/pages.css";
import { CircleCheck, GitMerge, GitPullRequest, GitPullRequestClosed, GitPullRequestDraft, MessageSquare, SquareCheck } from "lucide-react";
import { compactAge } from "../../../lib/format";
import { Button, IconButton } from "../../../ui/controls";
import { ChecksCell, ChecksResult, CommentsCell, ReviewersCell, YourReviewCell, type CellEnv } from "./PullCells";
import { changesNeedYou, checksView, yourReview, type PullDetails, type PullRowEntry } from "../model/pullModel";
import { useLayoutWidth } from "../../../lib/useLayout";
import { detailsKey, type DetailsByKey } from "../model/pullModel";
import { FailedChecks } from "./FailedChecks";
import { RunMark } from "./RunMark";

/** A passing summary is insufficient until the forge confirms the current head merges cleanly. */
export const stateWord = (pull: PullRowEntry["pull"], mergeable?: string | null, waiting = false) =>
  pull.state === "merged"
    ? "Merged"
    : pull.state === "closed"
      ? "Closed"
      : pull.draft
        ? "Draft"
        : mergeable === "conflicting"
          ? "Conflicts"
          : pull.review_state === "approved" && pull.checks_state === "pass" && !pull.checks?.failing && !pull.checks?.running
            ? waiting ? "Checking merge status" : mergeable === "mergeable" ? "Ready to merge" : "Status unavailable"
            : null;
const STATE_ICON = { merged: GitMerge, closed: GitPullRequestClosed, draft: GitPullRequestDraft, open: GitPullRequest } as const;

/** The table's column titles. The comments column is named by its icon. */
export function PullsHead() {
  return (
    <div className="pulls-head" aria-hidden>
      <span />
      <span>Title and state</span>
      <span className="h-checks" aria-hidden>
        <span className="h-checks-word">Checks</span>
        <SquareCheck size={14} className="h-checks-icon" aria-hidden />
      </span>
      <span className="h-reviewers">Reviewers</span>
      <span className="h-yours">Your review</span>
      <span className="h-comments">
        <MessageSquare size={14} aria-hidden />
      </span>
      <span className="h-age">Updated</span>
    </div>
  );
}

/** Six static rows at the real row height, for a list or a filter that is still waiting. */
export function PullsSkeleton() {
  return (
    <ul className="pull-rows pull-skel" aria-hidden>
      {Array.from({ length: 6 }, (_, at) => (
        <li key={at}>
          <i className="pull-skel-icon" />
          <span className="pull-skel-title">
            <i style={{ width: "55%" }} />
            <i style={{ width: "30%" }} />
          </span>
          <i className="pull-skel-checks" />
          <span className="h-reviewers" />
          <i className="pull-skel-review h-yours" />
          <span className="h-comments" />
          <i className="pull-skel-updated h-age" />
        </li>
      ))}
    </ul>
  );
}

/**
 * The checks line of a phone row, and what takes the place of the columns that width hides: Changes requested, as a
 * neutral label (amber only on the person's own pull request), and the small amber Review requested marker when a review
 * is asked of the person. Only CSS shows it, under 600 px; the hidden cells it replaces are not read out then.
 */
function PhoneLine({ entry, details, env }: { entry: PullRowEntry; details: PullDetails | undefined; env: CellEnv }) {
  const view = checksView(entry.pull);
  const mine = details ? yourReview(details, env.viewers) : undefined;
  const asked = mine !== undefined && mine !== null && mine.tone === "act" && mine.label === "Review requested";
  const changes = !entry.pull.draft && entry.pull.review_state === "changes_requested";
  if (!view && !changes && !asked) return null;
  return (
    <span className="pull-phone-line">
      {view ? <ChecksResult view={view} /> : null}
      {changes ? (
        <span className="pull-phone-changes" data-tone={changesNeedYou(entry.pull, env.viewers) ? "act" : undefined}>
          Changes requested
        </span>
      ) : null}
      {asked ? <span className="pull-phone-asked">Review requested</span> : null}
    </span>
  );
}

export interface PullRowsProps {
  rows: readonly PullRowEntry[];
  details: DetailsByKey;
  /** The pull requests a crew run made, by `detailsKey`: the rows the marker leads. */
  runs: ReadonlySet<string>;
  env: CellEnv;
  picked: readonly PullRowEntry[];
  revealed: boolean;
  /** Merging needs the forge, so it is not offered with no network. */
  online: boolean;
  projectName(id: string): string;
  /** Overrides the second-line project/repository label (returns null to omit when one repo is chosen). */
  rowLabel?(entry: PullRowEntry): string | null;
  onPick(entry: PullRowEntry): void;
  /** Opens the pull request on its first tab. */
  onOpen(entry: PullRowEntry): void;
  /** Opens the pull request at its Run page, which is the row's Crew run marker. */
  onOpenRun(entry: PullRowEntry): void;
  onReopen(entry: PullRowEntry): void;
  onReady(entry: PullRowEntry): void;
  onMerge(entry: PullRowEntry): void;
  onClose(entry: PullRowEntry): void;
}

export function PullRows(props: PullRowsProps) {
  const { rows, details, runs, env, picked } = props;
  const listRef = useRef<HTMLUListElement>(null);
  // The phone row's third line duplicates what the hidden columns say, so it is rendered only in the phone layout.
  const phone = useLayoutWidth() === "phone";

  const onListKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    const target = event.target as HTMLElement | null;
    if (target?.closest("input, textarea, select, [contenteditable='true'], [role='dialog']")) return;
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>(".pull-open");
    if (!buttons || buttons.length === 0) return;
    const current = Array.from(buttons).findIndex((btn) => btn === document.activeElement || btn.closest("li")?.contains(document.activeElement));
    if (current < 0) return;
    event.preventDefault();
    const next = event.key === "ArrowDown" ? Math.min(current + 1, buttons.length - 1) : Math.max(current - 1, 0);
    buttons[next]?.focus();
  };

  return (
    <ul ref={listRef} className="pull-rows" aria-label="Pull requests" data-reveal={props.revealed || undefined} onKeyDown={onListKeyDown}>
      {rows.map((entry) => {
        const { project_id: project, repo_id: repoId, pull } = entry;
        const rowKey = detailsKey(project, pull.number, repoId);
        const isPicked = picked.some(
          (one) => one.project_id === project && one.pull.number === pull.number && (one.repo_id ?? null) === (repoId ?? null),
        );
        const row = details.get(rowKey);
        const placeName = props.rowLabel ? props.rowLabel(entry) : props.projectName(project);
        // Whether it merges cleanly comes with the row's details, so the word waits for them.
        const word = stateWord(pull, row?.mergeable, row === undefined && env.status !== "failed" && env.status !== "ready");
        return (
          <li
            key={rowKey}
            onClick={(event) => {
              if (!(event.target as HTMLElement).closest("button, input, a, .pull-cell[tabindex]")) props.onOpen(entry);
            }}
          >
            <span className="pull-lead" data-picked={isPicked || undefined}>
              {(() => {
                const Icon = STATE_ICON[pull.state === "merged" ? "merged" : pull.state === "closed" ? "closed" : pull.draft ? "draft" : "open"];
                return <Icon size={14} className="pull-lead-icon" aria-hidden />;
              })()}
              <input
                type="checkbox"
                className="pull-row-pick"
                aria-label={`Select #${pull.number}`}
                checked={isPicked}
                onChange={() => props.onPick(entry)}
              />
            </span>
            {/* The title opens the pull request; the metadata line sits beside it, so the marker on it is a control of
                its own rather than a button inside the row's button. */}
            <span className="pull-titleline">
              <button type="button" className="pull-open" data-queue-key={rowKey} onClick={() => props.onOpen(entry)}>
                <span className="pull-row-title">
                  <span className="pull-row-name" data-quiet={pull.draft || pull.state !== "open" || undefined}>
                    {pull.title}
                  </span>
                  {word ? <span className="pull-state-word">{word}</span> : null}
                </span>
              </button>
              <small className="pull-row-meta">
                {runs.has(rowKey) ? <RunMark first pull={pull.number} onOpen={() => props.onOpenRun(entry)} /> : null}
                <strong>#{pull.number}</strong>{[pull.head, placeName, pull.author].filter((part) => Boolean(part?.trim())).map((part, index) => <span key={index}> · {part}</span>)}
              </small>
              {row?.approval_count != null && row.approval_count > 0 ? <small className="pull-approvals">{row.approval_count} {row.approval_count === 1 ? "approval" : "approvals"}</small> : null}
              {(pull.checks?.failing ?? 0) > 0 || pull.checks_state === "fail" ? <FailedChecks entry={entry} /> : null}
            </span>
            {phone ? <PhoneLine entry={entry} details={row} env={env} /> : null}
            <ChecksCell entry={entry} env={env} />
            <ReviewersCell entry={entry} details={row} env={env} />
            <YourReviewCell entry={entry} details={row} env={env} />
            <CommentsCell entry={entry} details={row} env={env} />
            <span className="pull-age h-age">{pull.updated_at ? compactAge(pull.updated_at) : ""}</span>
            <span className="pull-row-actions">
              {pull.state === "closed" ? (
                <Button small aria-label={`Reopen #${pull.number}`} onClick={() => props.onReopen(entry)}>
                  Reopen
                </Button>
              ) : null}
              {pull.state === "open" && pull.draft ? (
                <IconButton label={`Ready for review #${pull.number}`} onClick={() => props.onReady(entry)}>
                  <CircleCheck size={14} aria-hidden />
                </IconButton>
              ) : null}
              {pull.state === "open" ? (
                <>
                  {word === "Ready to merge" && props.online ? (
                    <Button small tone="primary" aria-label={`Merge #${pull.number}`} onClick={() => props.onMerge(entry)}>
                      Merge
                    </Button>
                  ) : null}
                  <Button small aria-label={`Close #${pull.number}`} onClick={() => props.onClose(entry)}>
                    Close
                  </Button>
                </>
              ) : null}
            </span>
          </li>
        );
      })}
    </ul>
  );
}
