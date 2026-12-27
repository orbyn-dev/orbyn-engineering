import { FileDiff } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { MAX_PROMPT_CHARS, charactersOver, chipLabel, promptWithChips, type ReviewChip } from "../../../product/composer/composerContext";
import { reviewDrafts } from "../../../product/composer/reviewBatch";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { Empty } from "../../../product/ui/states";
import { openThreadFileInCode } from "../files/openInEditor";
import { ForgeComments } from "./ForgeComments";
import { SendAllDialog } from "./SendAllDialog";
import { forgeGroups, useForgeComments } from "./useForgeComments";

const NO_CHIPS: never[] = [];

const focusWithinOrBody = (container: HTMLElement | null) => {
  const active = document.activeElement;
  return !active || active === document.body || Boolean(container?.contains(active));
};

/** One comment: where it is, its state and text (always as text), and what can be done with it. */
function Item({
  threadId,
  chip,
  sent,
  waiting,
  registerEditButton,
  onDelete,
}: {
  threadId: string;
  chip: ReviewChip;
  sent: boolean;
  waiting: boolean;
  registerEditButton?: (id: string, element: HTMLButtonElement | null) => void;
  onDelete?: (id: string) => void;
}) {
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const itemRef = useRef<HTMLLIElement>(null);
  const editBtnRef = useRef<HTMLButtonElement | null>(null);
  const restoreEditRef = useRef(false);
  const cwd = useWorkspace((state) => state.threads[threadId]?.cwd);
  const label = chipLabel(chip);

  useLayoutEffect(() => {
    if (text !== null || !restoreEditRef.current) return;
    restoreEditRef.current = false;
    if (focusWithinOrBody(itemRef.current)) editBtnRef.current?.focus();
  }, [text]);

  const cancel = () => {
    restoreEditRef.current = focusWithinOrBody(itemRef.current);
    setText(null);
    setError(null);
  };

  const save = () => {
    if (text === null || !text.trim()) return;
    const next = { ...chip, comment: text.trim() };
    const have = useComposerChips.getState().chips[threadId] ?? [];
    const all = have.map((current) => current.id === chip.id ? next : current);
    if (charactersOver(promptWithChips(useUi.getState().drafts[threadId] ?? "", all)) > 0) {
      setError(`This comment would make your message too long (the limit is ${MAX_PROMPT_CHARS.toLocaleString()} characters). Shorten it.`);
      return;
    }
    restoreEditRef.current = focusWithinOrBody(itemRef.current);
    useComposerChips.getState().update(threadId, next);
    setText(null);
    setError(null);
  };
  return <li ref={itemRef} className="review-item" data-state={sent ? "open" : "draft"}>
    <div className="review-item-head">
      <button type="button" className="review-path" title={chip.path} aria-label={`Open ${label}`}
        onClick={() => void openThreadFileInCode(threadId, chip.path, {
          line: chip.line,
          endLine: chip.endLine ?? null,
          cwd: chip.sourceCwd ?? cwd ?? "",
          repoId: chip.repoId,
        })}>
        <bdi>{label}</bdi>
      </button>
      {sent ? <span className="review-badge">{waiting ? "Waiting for the agent" : "Sent"}</span>
        : <span className="review-badge">Draft</span>}
      {chip.stale ? <span className="review-badge" data-tone="warn" title="The file was edited: this text may have changed or moved">Out of date</span> : null}
    </div>
    {text === null ? <p className="review-comment">{chip.comment}</p> : <>
      <label className="sr-only" htmlFor={`review-edit-${chip.id}`}>Comment</label>
      <textarea id={`review-edit-${chip.id}`} aria-label="Comment" maxLength={20000} value={text} autoFocus onChange={(event) => setText(event.target.value)} />
      {error ? <p role="alert" className="field-error">{error}</p> : null}
    </>}
    {sent ? null : <div className="review-actions">
      {text === null ? <>
        <Button
          ref={(element) => {
            editBtnRef.current = element;
            registerEditButton?.(chip.id, element);
          }}
          small
          tone="quiet"
          aria-label={`Edit comment on ${label}`}
          onClick={() => setText(chip.comment)}
        >
          Edit
        </Button>
        <Button
          small
          tone="quiet"
          aria-label={`Delete comment on ${label}`}
          onClick={() => (onDelete ? onDelete(chip.id) : useComposerChips.getState().remove(threadId, chip.id))}
        >
          Delete
        </Button>
      </> : <>
        <Button small onClick={cancel}>Cancel</Button>
        <Button small tone="primary" disabled={!text.trim()} onClick={save}>Save</Button>
      </>}
    </div>}
  </li>;
}

/**
 * Every line comment on this thread's changes. Drafts are the review chips waiting above the composer (file and diff
 * comments alike); Open ones were sent this session. Send all to engine sends the drafts the file filter shows as one message, and says how many when the filter hides some. The linked
 * pull request's forge threads follow under their own groups.
 */
export function ReviewPanel({ threadId }: { threadId: string }) {
  const thread = useWorkspace((state) => state.threads[threadId]);
  const forgeRead = useForgeComments(threadId, thread?.project_id ?? "");
  const drafts = reviewDrafts(useComposerChips((state) => state.chips[threadId] ?? NO_CHIPS));
  const open = reviewDrafts(useComposerChips((state) => state.sent[threadId] ?? NO_CHIPS));
  const [file, setFile] = useState("");
  const [confirming, setConfirming] = useState<ReviewChip[] | null>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const editButtonsRef = useRef(new Map<string, HTMLButtonElement>());
  const pendingDeleteFocusRef = useRef<{ nextId: string | null; host: HTMLElement | null } | null>(null);
  const forge = forgeGroups(forgeRead.data);

  useLayoutEffect(() => {
    const pending = pendingDeleteFocusRef.current;
    if (!pending) return;
    pendingDeleteFocusRef.current = null;
    if (!focusWithinOrBody(panelRef.current)) return;
    if (pending.nextId) {
      const nextBtn = editButtonsRef.current.get(pending.nextId);
      if (nextBtn?.isConnected) {
        nextBtn.focus();
        return;
      }
    }
    const panel = panelRef.current;
    if (panel) {
      const heading = panel.querySelector<HTMLElement>("section h4 button, section h4");
      if (heading) {
        if (heading.tagName !== "BUTTON" && !heading.hasAttribute("tabindex")) heading.tabIndex = -1;
        heading.focus();
        return;
      }
    }
    const emptyTarget = pending.host?.querySelector<HTMLElement>(".empty-title, .empty");
    if (emptyTarget) {
      if (!emptyTarget.hasAttribute("tabindex")) emptyTarget.tabIndex = -1;
      emptyTarget.focus();
    }
  }, [drafts, open, forgeRead.status, forgeRead.data, file]);

  if (!thread) {
    return drafts.length === 0 && open.length === 0
      ? <Empty title="No review comments" />
      : null;
  }
  if (drafts.length === 0 && open.length === 0 && forge.open.length === 0 && forge.resolved.length === 0
    && forgeRead.status === "ready") {
    return <Empty title="No review comments" />;
  }
  const forgeFiles = [...forge.open, ...forge.resolved].flatMap((item) => item.path === null ? [] : [item.path]);
  const files = [...new Set([...drafts, ...open].map((chip) => chip.path).concat(forgeFiles))];
  const activeFile = file !== "" && files.includes(file) ? file : "";
  const shown = (list: ReviewChip[]) => list.filter((chip) => activeFile === "" || chip.path === activeFile);
  const visibleDrafts = shown(drafts);
  const visibleOpen = shown(open);

  const registerEditButton = (id: string, element: HTMLButtonElement | null) => {
    if (element) editButtonsRef.current.set(id, element);
    else editButtonsRef.current.delete(id);
  };

  const handleDelete = (id: string) => {
    if (focusWithinOrBody(panelRef.current)) {
      const index = visibleDrafts.findIndex((chip) => chip.id === id);
      const nextId =
        (index >= 0 ? visibleDrafts[index + 1]?.id ?? visibleDrafts[index - 1]?.id : undefined) ?? null;
      pendingDeleteFocusRef.current = { nextId, host: panelRef.current?.parentElement ?? null };
    } else {
      pendingDeleteFocusRef.current = null;
    }
    useComposerChips.getState().remove(threadId, id);
  };

  return <div ref={panelRef} className="review-panel">
    {files.length > 1 ? <label className="review-filter"><span className="sr-only">Filter by file</span>
      <NativeSelect
        ariaLabel="Filter by file"
        value={activeFile}
        options={[{ value: "", label: "All files" }, ...files.map((path) => ({ value: path, label: path }))]}
        onChange={setFile}
      /></label> : null}
    {visibleDrafts.length > 0 ? <section aria-label="Drafts">
      <div className="review-group-head">
        <h4>Drafts · {visibleDrafts.length}</h4>
        <Button small tone="primary" icon={<FileDiff size={13} aria-hidden />} onClick={() => setConfirming(visibleDrafts)}>
          {visibleDrafts.length === drafts.length ? "Send all to engine" : `Send ${visibleDrafts.length} to engine`}
        </Button>
      </div>
      <ul className="review-list">
        {visibleDrafts.map((chip) => (
          <Item
            key={chip.id}
            threadId={threadId}
            chip={chip}
            sent={false}
            waiting={false}
            registerEditButton={registerEditButton}
            onDelete={handleDelete}
          />
        ))}
      </ul>
    </section> : null}
    {visibleOpen.length > 0 ? <section aria-label="Open">
      <div className="review-group-head"><h4>Open · {visibleOpen.length}</h4></div>
      <ul className="review-list">{visibleOpen.map((chip) => <Item key={chip.id} {...{ threadId, chip }} sent waiting={thread.active_run !== null} />)}</ul>
    </section> : null}
    <ForgeComments threadId={threadId} cwd={thread.cwd} file={activeFile} read={forgeRead} onRetry={forgeRead.reload} />
    {confirming ? <SendAllDialog thread={thread} drafts={confirming} onClose={() => setConfirming(null)} /> : null}
  </div>;
}
