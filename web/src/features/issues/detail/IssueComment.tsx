import { useCommentFocus } from "./useCommentFocus";
import { useId } from "react";
import { createStore, useStore } from "zustand";
import { ApiFailure } from "../../../api/client";
import { Button } from "../../../ui/controls";
import { issuesApi, markNotOffered, useCommentRefused } from "../api";
import type { IssueDetail } from "../contract";
import { COMMENT_MAX, byteLength, commentProblem, routeAbsent } from "../model/edit";
import type { IssueWriter } from "./IssueEdit";
import { useQueuePlace } from "../../../lib/useQueueReturn";
import { reasonOf } from "../model/model";

// A completion may reach a different mount of the same comment box.
interface Draft {
  draft: string;
  error: string | null;
  // A lost acknowledgement is not permission to repeat a POST.
  unconfirmed?: Set<string>;
}
const issueDrafts = () => createStore<Record<string, Draft>>(() => ({}));

/**
 * The comment box under an issue's comments, the way the issue page's other editors are drawn: a minimal inline form (no
 * frame draws it yet). It follows their rules:
 *
 * - The text is the person's, and it goes out as the `body` field of `POST /api/issues/item/comment`, never as markup.
 * - One click is one write, through the page's own guard: while a write is in flight a second click, or another control's
 *   write, sends nothing.
 * - An uncertain outcome keeps the draft and checks the tracker before offering a resend.
 * - A blank comment, or one over 64 KiB, is refused on this side before anything is sent.
 * - A 405, a 404 that is not `not_found`, or the SPA fallback's own 404 `not_found` means this service has no comment route: the
 *   box stays disabled with a calm note for the life of this client.
 */
export function CommentBox({ issue, draftKey: key, write, writing, refreshing, failed = null }: { issue: IssueDetail | null; refreshing: boolean; failed?: "missing" | "retry" | null; draftKey: string; write: IssueWriter; writing: boolean }) {
  const refused = useCommentRefused();
  const drafts = useQueuePlace(issueDrafts);
  const entry = useStore(drafts, (all) => all[key]);
  const draft = entry?.draft ?? "";
  const error = entry?.error;
  const update = (value: string, failure: string | null = null, unconfirmed?: Set<string>) => {
    const next = { ...drafts.getState() };
    if (value) next[key] = { draft: value, error: failure, unconfirmed };
    else delete next[key];
    drafts.setState(next, true);
  };
  const field = useId();
  const { ref, continuing } = useCommentFocus(key, !!issue);
  const loading = refreshing || (!issue && !failed);
  if (!issue && !(continuing && loading) && !(failed && draft !== "")) return null;
  const bytes = byteLength(draft);
  const problem = commentProblem(draft);
  const over = bytes > COMMENT_MAX;
  const near = !over && bytes >= COMMENT_MAX * 0.9;
  // An untouched box is not a mistake: the empty comment is said only once something was typed and taken back.
  const shown = draft === "" ? null : problem;
  const save = async () => {
    if (!issue || refreshing || writing || problem) return;
    const text = draft;
    const api = issuesApi();
    let unconfirmed = entry?.unconfirmed;
    try {
      const done = await write(async () => {
        if (!unconfirmed) {
          try {
            const posted = await api.comment(issue, text);
            return { ...issue, comments: [...issue.comments, posted], comment_count: issue.comment_count + 1 };
          } catch (failure) {
            if (failure instanceof ApiFailure && failure.status >= 400 && failure.status < 500 && failure.status !== 408) throw failure;
            unconfirmed = new Set(issue.comments.map((comment) => comment.id));
          }
        }
        return api.get(issue);
      });
      if (!done || drafts.getState()[key]?.draft !== text) return;
      if (!unconfirmed) {
        update("");
        return;
      }
      // Text alone cannot confirm authorship. Preserve the draft and never replay it automatically.
      const before = unconfirmed;
      const match = done.comments.some((comment) => !before.has(comment.id) && comment.body === text);
      if (match) update(text, "A matching comment appeared. Check it before posting again.", unconfirmed);
      else update(text, "Couldn’t confirm the post. No matching comment is visible yet. Check before retrying.");
    } catch (failure) {
      if (drafts.getState()[key]?.draft !== text) return;
      if (unconfirmed) {
        update(text, "Couldn’t confirm the post. Check the tracker again before retrying.", unconfirmed);
      } else if (failure instanceof ApiFailure && routeAbsent(failure.status, failure.code, failure.message)) {
        if (api === issuesApi()) markNotOffered("comment");
      } else {
        update(text, `${reasonOf(failure)} Nothing changed.`);
      }
    }
  };
  if (refused) {
    return (
      <form className="iss-edit iss-comment" aria-label="Comment">
        <label htmlFor={field} className="iss-edit-label">Comment</label>
        <textarea id={field} rows={4} disabled />
        <div className="iss-edit-foot">
          <span className="iss-edit-count iss-quiet">Commenting is not available in this version.</span>
          <Button small type="submit" disabled>Comment</Button>
        </div>
      </form>
    );
  }
  const statusHint = loading
    ? "You can post once this issue loads."
    : failed === "retry"
      ? "Retry loading the issue to post."
      : failed === "missing"
        ? "This issue isn’t available. Your draft is kept here so you can copy it."
        : null;
  return (
    <form className="iss-edit iss-comment" aria-label="Comment" onSubmit={(event) => { event.preventDefault(); void save(); }}>
      <label htmlFor={field} className="iss-edit-label">Comment</label>
      <textarea
        ref={ref}
        id={field}
        rows={4}
        value={draft}
        disabled={writing}
        aria-invalid={shown !== null || undefined}
        onChange={(event) => update(event.target.value)}
      />
      {statusHint ? <p className="iss-quiet" role="status">{statusHint}</p> : null}
      <div className="iss-edit-foot">
        {over || near || bytes >= COMMENT_MAX * 0.8 ? (
          <span className={over ? "iss-edit-count iss-edit-over" : near ? "iss-edit-count iss-edit-warn" : "iss-edit-count iss-quiet"}>{Math.ceil(bytes / 1024)} of {COMMENT_MAX / 1024} KiB</span>
        ) : null}
        <Button small tone="primary" type="submit" busy={writing} disabled={!issue || refreshing || problem !== null}>{entry?.unconfirmed ? "Check again" : "Comment"}</Button>
      </div>
      {shown ? <p className="iss-edit-error" role="alert">{shown}</p> : null}
      {error ? <p className="iss-edit-error" role="alert">{error}</p> : null}
    </form>
  );
}
