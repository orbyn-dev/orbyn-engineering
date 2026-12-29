import { useStore } from "zustand";
import { replyDrafts, useSubmissionState, type ReviewRevision } from "./reviewRevision";
import { allows, canRequestChanges, hostName, matchedReviewHead, PullHost, reviewHead, scopedHost } from "./pullHost";
import { ProviderNotice } from "./ProviderNotice";
import { Check, CornerDownRight, Pencil, SmilePlus } from "lucide-react";
import { useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { PullComment, PullConversation as PullConversationData, PullThread } from "../../../api/types";
import { relativeTime } from "../../../lib/format";
import { pullChanged } from "../model/pullTopics";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button, IconButton } from "../../../ui/controls";
import { Menu } from "../../../ui/Menu";
import { DisclosureRow, StatusPill } from "../../../ui/native";
import { Presence } from "../../../ui/Presence";
import { Markdown } from "../../content";
import { pullsIn } from "../api";
import { repoPart, usePullRepo } from "./pullRepo";

const REACTIONS: [string, string][] = [
  ["+1", "👍"],
  ["-1", "👎"],
  ["laugh", "😄"],
  ["hooray", "🎉"],
  ["confused", "😕"],
  ["heart", "❤️"],
  ["rocket", "🚀"],
  ["eyes", "👀"],
];

function Comment({
  projectId,
  number,
  comment,
  onChanged,
}: {
  projectId: string;
  number: number;
  comment: PullComment;
  onChanged(): void;
}) {
  const detail = useContext(PullHost);
  const repoId = usePullRepo(), api = pullsIn(repoId, reviewHead(detail));
  const editable = detail?.forge !== "forgejo" || !comment.id.startsWith("review:");
  const [draft, setDraft] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const saving = useRef(false);
  const area = useRef<HTMLTextAreaElement>(null);
  const editBtn = useRef<HTMLButtonElement>(null);
  const wasOpen = useRef(false);
  const open = draft !== null;
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const pushToast = useUi((state) => state.pushToast);
  useEffect(() => {
    if (open) { wasOpen.current = true; area.current?.focus(); }
    else if (wasOpen.current) {
      wasOpen.current = false;
      if (!document.activeElement || document.activeElement === document.body) editBtn.current?.focus();
    }
  }, [open]);
  const cancel = () => { if (!busy && !saving.current) setDraft(null); };
  const onEditKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); cancel(); }
  };
  const save = async () => {
    if (draft === null || !draft.trim() || saving.current) return;
    saving.current = true;
    setBusy(true);
    try {
      await api.editComment(projectId, number, comment.id, comment.kind, draft);
      setDraft(null);
      onChanged();
    } catch (failure) {
      pushToast(`Couldn't save that. ${toFailure(failure).message}`);
    } finally {
      saving.current = false;
      setBusy(false);
    }
  };
  const react = (content: string) => {
    api.react(projectId, number, comment.id, comment.kind, content).then(
      () => pushToast("Reaction added"),
      (failure: unknown) => pushToast(`Couldn't react. ${toFailure(failure).message}`),
    );
  };
  const author = comment.author ?? "someone";
  return (
    <article className="pull-comment" aria-label={`Comment by ${author}`}>
      <header>
        <strong>{comment.author ?? "Unknown"}</strong>
        {comment.created_at ? <time>{relativeTime(comment.created_at)}</time> : null}
        <span className="pull-comment-actions">
          {editable && allows(detail, "react") ? <IconButton
            label={`React to comment by ${author}`}
            title="React"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setMenu({ x: rect.left, y: rect.bottom + 4 });
            }}
          >
            <SmilePlus size={14} aria-hidden />
          </IconButton> : null}
          {editable && allows(detail, "edit_comment") ? <IconButton ref={editBtn} label={`Edit comment by ${author}`} title="Edit comment" onClick={() => setDraft(comment.body)}>
            <Pencil size={14} aria-hidden />
          </IconButton> : null}
        </span>
      </header>
      {draft === null ? (
        <Markdown text={comment.body} projectId={projectId} />
      ) : (
        <>
          <textarea ref={area} aria-label="Edit comment text" rows={3} value={draft} disabled={busy} onChange={(event) => setDraft(event.target.value)} onKeyDown={onEditKeyDown} />
          <div className="pull-form-actions" onKeyDown={onEditKeyDown}>
            <Button small disabled={busy} onClick={cancel}>
              Cancel
            </Button>
            <Button small tone="primary" busy={busy} disabled={!draft.trim()} onClick={() => void save()}>
              Save
            </Button>
          </div>
        </>
      )}
      <Presence>{menu ? (
        <Menu
          x={menu.x}
          y={menu.y}
          label="Reactions"
          items={(detail?.forge === "azure" ? REACTIONS.slice(0, 1) : REACTIONS).map(([content, emoji]) => ({ label: `${emoji} ${content}`, onSelect: () => react(content) }))}
          onClose={() => setMenu(null)}
        />
      ) : null}</Presence>
    </article>
  );
}

function Thread({
  projectId,
  number,
  thread,
  replies,
  scope,
  onChanged,
}: {
  projectId: string;
  number: number;
  thread: PullThread;
  scope: string;
  replies: ReturnType<typeof replyDrafts>;
  onChanged(): void;
}) {
  const detail = useContext(PullHost);
  const repoId = usePullRepo(), api = pullsIn(repoId, reviewHead(detail));
  const first = thread.comments[0];
  const key = scope + JSON.stringify([thread.id, first?.id]);
  const entry = useStore(replies, (all) => all[key]);
  const reply = entry?.draft;
  const head = reviewHead(detail);
  const rejected = Boolean(head && entry?.rejection?.head === head);
  const stale = Boolean(reply?.text && reply.head !== head);
  const update = (next: typeof entry) => {
    const all = { ...replies.getState() };
    if (next && (next.draft.text || next.sending || next.error || next.rejection)) all[key] = next;
    else delete all[key];
    replies.setState(all, true);
  };
  const send = async () => {
    if (!first || !reply?.text.trim() || stale || rejected || replies.getState()[key]?.sending) return;
    update({ draft: reply, sending: true });
    try {
      await api.comment(projectId, number, reply.text, first.id);
    } catch (failure) {
      const draft = replies.getState()[key]?.draft ?? reply;
      if (head && toFailure(failure).code === "pull_head_changed") {
        update({ draft, rejection: { head, failure: toFailure(failure) }, error: "This commit changed. Refresh the review before replying." });
        return;
      }
      update({ draft, error: `Couldn't reply. ${toFailure(failure).message}` });
      return;
    }
    // Identical text typed again while waiting is still a separate draft.
    const current = replies.getState()[key]?.draft;
    update(current && current !== reply ? { draft: current } : undefined);
  };
  const [open, setOpen] = useState(!thread.resolved);
  const pushToast = useUi((state) => state.pushToast);
  const act = (work: Promise<void>, failed: string) => {
    work.then(onChanged, (failure: unknown) => pushToast(`${failed} ${toFailure(failure).message}`));
  };
  const location = `${thread.path ?? "conversation"}${thread.line ? `:${thread.line}` : ""}`;
  return (
    <DisclosureRow
      className="pull-thread"
      open={open}
      onOpenChange={setOpen}
      title={
        <>
          {thread.path ?? "Conversation"}
          {thread.line ? `:${thread.line}` : ""}
        </>
      }
      meta={thread.resolved ? <StatusPill tone="done" label="Resolved" /> : undefined}
    >
      {thread.comments.map((comment) => (
        <Comment key={comment.id} projectId={projectId} number={number} comment={comment} onChanged={onChanged} />
      ))}
      {!allows(detail, "reply") && !allows(detail, "resolve") ? (
        <ProviderNotice message={`Open the discussion in ${hostName(detail)} to reply or resolve this thread.`} />
      ) : null}
      {allows(detail, "reply") ? (
        <>
          <textarea
            aria-label={`Reply on ${thread.path ?? "conversation"}`}
            placeholder="Reply"
            rows={2}
            value={reply?.text ?? ""}
            onChange={(event) => update({
              draft: { text: event.target.value, head: reply?.text ? reply.head : head },
              sending: entry?.sending, rejection: rejected ? entry?.rejection : undefined,
              error: rejected ? entry?.error : undefined,
            })}
          />
          {entry?.error && (!entry.rejection || rejected) ? <p role="alert">{entry.error}</p> : null}
          {stale && !rejected && head && reply ? (
            <Button small disabled={entry?.sending} onClick={() => update({ draft: { ...reply, head } })}>
              Use reply on {head.slice(0, 8)}
            </Button>
          ) : null}
        </>
      ) : null}
      <div className="pull-form-actions">
        {allows(detail, "reply") ? <Button
          small
          aria-label={`Reply on ${location}`}
          icon={<CornerDownRight size={14} aria-hidden />}
          disabled={entry?.sending || stale || rejected || !reply?.text.trim() || !first}
          onClick={() => void send()}
        >
          Reply
        </Button> : null}
        {allows(detail, "resolve") ? <Button
          small
          aria-label={`${thread.resolved ? "Unresolve" : "Resolve"} ${location}`}
          icon={<Check size={14} aria-hidden />}
          onClick={() => act(api.resolve(projectId, number, thread.id, !thread.resolved), "Couldn't change that.")}
        >
          {thread.resolved ? "Unresolve" : "Resolve"}
        </Button> : null}
      </div>
    </DisclosureRow>
  );
}

/** Reads the pull request's issue comments and line review threads; shared by the detail page and Conversation tab. */
export function usePullConversation(projectId: string, number: number, enabled = true, head?: string) {
  const repoId = usePullRepo(), api = pullsIn(repoId, head);
  return useAsync<PullConversationData>(
    `pull-comments:${projectId}${repoPart(repoId)}:${number}`,
    (signal) => api.conversation(projectId, number, signal),
    { enabled, keep: true, refreshOn: pullChanged(projectId, number) },
  );
}

export type PullConversationRead = ReturnType<typeof usePullConversation>;

/** Comments and line threads, with the review form at the end. */
export function PullConversation({
  projectId,
  number,
  review,
  shared,
}: {
  projectId: string;
  number: number;
  review?: ReviewRevision;
  shared?: PullConversationRead;
}) {
  const detail = useContext(PullHost);
  const repoId = usePullRepo(), api = pullsIn(repoId, reviewHead(detail));
  const own = useAsync(`pull-comments:${projectId}${repoPart(repoId)}:${number}`, (signal) =>
    api.conversation(projectId, number, signal),
    { enabled: !shared, refreshOn: pullChanged(projectId, number) },
  );
  const conversation = shared ?? own;
  const [localReplies] = useState(replyDrafts);
  const replies = review?.drafts?.replies ?? localReplies;
  const scope = JSON.stringify([projectId, repoId, number]);
  const currentHead = reviewHead(detail);
  const reload = conversation.reload;
  // Subscribe before thread rows load. A new foreground read supersedes a stale one.
  useLayoutEffect(() => replies.subscribe((next, previous) => {
    for (const [key, prior] of Object.entries(previous)) {
      if (!prior.sending || next[key]?.sending || !key.startsWith(scope)) continue;
      const settled = next[key];
      if (!settled?.error) reload();
      else if (settled.rejection && settled.rejection.head === currentHead) review?.reject(settled.rejection.failure);
    }
  }), [replies, scope, currentHead, reload, review]);
  const localBody = useState("");
  const [body, setBody] = review?.drafts?.conversation ?? localBody;
  const localState = useSubmissionState();
  const state = review?.drafts?.conversationState ?? localState;
  const [draftHead, setDraftHead] = state.head;
  const [incomplete, setIncomplete] = state.incomplete;
  const head = review ? matchedReviewHead(detail, review.head) : reviewHead(detail);
  const stale = !!draftHead && draftHead !== reviewHead(detail);
  const clear = () => {
    setBody("");
    setDraftHead(undefined);
    setIncomplete(false);
  };
  const [busy, setBusy] = state.busy;
  const pushToast = useUi((state) => state.pushToast);
  const comments = useMemo(() => conversation.data?.comments ?? [], [conversation.data]);
  const threads = conversation.data?.threads ?? [];
  const canComment = allows(detail, "comment");
  const canReview = allows(detail, "review");
  const send = async (event: string | null) => {
    if (event === "request_changes" && !canRequestChanges(detail)) return;
    if (busy || stale || incomplete || (event ? !canReview || !head : !canComment)) return;
    setBusy(true);
    try {
      if (event) await api.review(projectId, number, event, body, review ? [] : undefined, undefined, head);
      else await api.comment(projectId, number, body);
      clear();
      conversation.reload();
    } catch (failure) {
      if ((event || scopedHost(detail)) && review?.reject(failure)) return;
      if (toFailure(failure).code === "review_incomplete") setIncomplete(true);
      pushToast(`Couldn't send that. ${toFailure(failure).message}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="pull-section">
      <h3>Conversation</h3>
      {scopedHost(detail) && conversation.error ? (
        <ProviderNotice section="Conversation" error={conversation.error} retry={conversation.reload} />
      ) : scopedHost(detail) && conversation.status === "ready" && !comments.length && !threads.length ? (
        <p className="muted">No comments yet</p>
      ) : null}
      {comments.map((comment) => (
        <Comment key={comment.id} projectId={projectId} number={number} comment={comment} onChanged={conversation.reload} />
      ))}
      {threads.map((thread) => (
        <Thread key={thread.id} scope={scope} replies={replies} projectId={projectId} number={number} thread={thread} onChanged={conversation.reload} />
      ))}
      {canComment || canReview ? (
        <>
          <textarea
            aria-label="Leave a comment"
            placeholder="Leave a comment"
            rows={3}
            value={body}
            disabled={busy}
            readOnly={stale || incomplete}
            onChange={(event) => {
              setBody(event.target.value);
              setDraftHead(event.target.value ? draftHead ?? reviewHead(detail) : undefined);
            }}
          />
          {incomplete || stale ? (
            <>
              <ProviderNotice message={incomplete
                ? "This review may already be on the host. Check the discussion before starting a new review."
                : "A new commit arrived. Review the changes before starting a new review."} />
              <Button small disabled={busy} onClick={clear}>Discard local review</Button>
            </>
          ) : (
            <div className="pull-form-actions">
              {canComment ? <Button small disabled={busy || !body.trim()} onClick={() => void send(null)}>Comment</Button> : null}
              {canReview ? (
                <>
                  <Button small disabled={busy || !head} onClick={() => void send("approve")}>Approve</Button>
                  {canRequestChanges(detail) && <Button small disabled={busy || !head || !body.trim()} onClick={() => void send("request_changes")}>Request changes</Button>}
                </>
              ) : null}
            </div>
          )}
        </>
      ) : !conversation.error ? <ProviderNotice message="Open the pull request to join the discussion." /> : null}
    </section>
  );
}
