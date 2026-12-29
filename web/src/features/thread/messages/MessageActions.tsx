import { isHistoricalRecord } from "../crew/AskChief";
import { Check, CornerUpLeft, Copy, GitBranch, Pencil, Quote, Undo2 } from "lucide-react";
import { createContext, useContext, useEffect, useRef, useState } from "react";
import { SavedMessageActions } from "../plan-review/PlanCorrectionAction";
import type { CrewQuoteAction } from "../crew/direct/quoteContext";
import { api } from "../api";
import { toFailure } from "../../../lib/useAsync";
import { navigate, parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { engineById, useWorkspace } from "../../../product/state/workspace";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { IconButton } from "../../../ui/controls";
import { CHIP_EXCERPT_LIMIT, chipId } from "../../../product/composer/composerContext";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Menu } from "../../../ui/Menu";
import { RestoreFilesDialog } from "../../panels";

/** The thread these messages belong to, when it isn't the one the page is on. */
export const ThreadScope = createContext<string | null>(null);

const openThread = () => {
  const route = parseRoute(window.location.hash);
  return route.name === "thread" ? route.id : null;
};

/** Hover actions on a message: copy, and rewind or fork at its run. */
export function MessageActions({ text, runId, role, done, at, quoteToBot }: { done?: boolean; text: string; runId: string | null; role: "user" | "assistant"; at?: string; quoteToBot?: CrewQuoteAction }) {
  const [copied, setCopied] = useState(false);
  const [rewinding, setRewinding] = useState(false);
  const [restoreFiles, setRestoreFiles] = useState(false);
  const [restoring, setRestoring] = useState(false);
  const [forking, setForking] = useState(false);
  const [quoteMenu, setQuoteMenu] = useState<{ x: number; y: number; trigger: HTMLButtonElement } | null>(null);
  const forkingRef = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const pushToast = useUi((state) => state.pushToast);
  const scoped = useContext(ThreadScope);
  const threadId = scoped ?? openThread();
  const thread = useWorkspace((state) => (threadId ? state.threads[threadId] : undefined));
  const engines = useWorkspace((state) => state.engines.data);
  const engineName = (thread && engineById(engines, thread.engine)?.name) || "The engine";
  const readOnly = isHistoricalRecord(thread);
  const parentId = thread?.lifecycle?.relation === "side_chat" ? thread.lifecycle.parent_thread_id : null;
  const parent = useWorkspace((state) => parentId ? state.threads[parentId] : undefined);
  const addToMain = () => {
    if (!parent) return;
    const ui = useUi.getState();
    const draft = ui.drafts[parent.id] ?? "";
    ui.setDraft(parent.id, draft + (draft ? "\n\n" : "") + "From a side chat:\n" + text.trim());
    pushToast("Added to your main draft. Review it before sending.");
  };
  const busy = thread ? thread.active_run !== null : true;

  const copy = () => {
    void navigator.clipboard?.writeText(text).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  };
  /** A selection in this reply wins; otherwise the whole reply is cited. */
  const cite = (button: HTMLButtonElement) => {
    if (!threadId) return;
    const reply = button.closest(".msg-assistant");
    const selection = window.getSelection();
    const range = selection?.rangeCount === 1 ? selection.getRangeAt(0) : null;
    const selected = range && reply?.contains(range.commonAncestorContainer) ? range.toString().trim() : "";
    const source = selected || text.trim();
    // Avoid splitting a surrogate pair at the composer limit.
    const excerpt = source.slice(0, CHIP_EXCERPT_LIMIT).replace(/[\uD800-\uDBFF]$/, "");
    if (!excerpt) return;
    useComposerChips.getState().add(threadId, { id: chipId(), kind: "citation", threadId, text: excerpt });
    pushToast(source.length > excerpt.length ? "Cited the first 4,000 characters" : "Cited in your message");
  };
  // Quote a Chief reply into the chosen bot's own direct draft; the Chief draft and its citations stay.
  const quoteToChosenBot = () => {
    if (!quoteToBot || !threadId || !text.trim()) return;
    quoteToBot.onQuote(text, at);
  };
  const fork = async () => {
    if (!threadId || !runId || forkingRef.current) return;
    forkingRef.current = true;
    setForking(true);
    try {
      const child = await api.forkThread(threadId, runId);
      useWorkspace.getState().putThread(child);
      navigate({ name: "thread", id: child.id });
    } catch (failure) {
      pushToast(`Couldn't fork. ${toFailure(failure).message}`);
    } finally {
      forkingRef.current = false;
      if (mounted.current) setForking(false);
    }
  };

  return (
    <div className="msg-actions">
      {!readOnly && role === "user" && runId ? (
        <IconButton label="Edit from here" disabled={busy} onClick={() => setRewinding(true)}>
          <Pencil size={14} aria-hidden />
        </IconButton>
      ) : null}
      <IconButton label="Copy message" onClick={copy}>
        {copied ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />}
      </IconButton>
      {parent && parent.project_id === thread?.project_id && !isHistoricalRecord(parent) && !parent.lifecycle?.archived_at &&
        !parent.project_removed && role === "assistant" && done && text.trim() ? (
        <IconButton label="Add to main draft" onClick={addToMain}>
          <CornerUpLeft size={14} aria-hidden />
        </IconButton>
      ) : null}
      {!readOnly && role === "assistant" && threadId ? (
        <IconButton
          label="Cite in your message"
          onMouseDown={(event) => event.preventDefault()}
          onClick={(event) => cite(event.currentTarget)}
        >
          <Quote size={14} aria-hidden />
        </IconButton>
      ) : null}
      {!readOnly && role === "assistant" && threadId && quoteToBot && text.trim() ? (
        quoteToBot.targets && quoteToBot.targets.length > 1 && quoteToBot.onQuoteTo ? (
          <IconButton
            label="Quote to bot"
            aria-haspopup="menu"
            aria-expanded={quoteMenu !== null}
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setQuoteMenu({ x: rect.left, y: rect.bottom + 4, trigger: event.currentTarget });
            }}
          >
            <Quote size={14} aria-hidden />
          </IconButton>
        ) : (
          <IconButton label={"Quote to " + quoteToBot.name} onClick={quoteToChosenBot}>
            <Quote size={14} aria-hidden />
          </IconButton>
        )
      ) : null}
      {quoteMenu && quoteToBot?.targets && quoteToBot.onQuoteTo ? (
        <Menu
          x={quoteMenu.x}
          y={quoteMenu.y}
          trigger={quoteMenu.trigger}
          label="Quote to bot"
          items={quoteToBot.targets.map((target) => ({
            label: `Quote to ${target.botName}`,
            onSelect: () => quoteToBot.onQuoteTo?.(target, text, at),
          }))}
          onClose={() => setQuoteMenu(null)}
        />
      ) : null}
      {!readOnly && thread?.lifecycle?.relation !== "side_chat" && role === "assistant" && runId ? (
        <IconButton label="Fork from this response" busy={forking} onClick={() => void fork()}>
          <GitBranch size={14} aria-hidden />
        </IconButton>
      ) : null}
      {!readOnly && role === "assistant" && runId ? (
        <IconButton label="Restore files to before this response" disabled={busy} onClick={() => setRestoring(true)}>
          <Undo2 size={14} aria-hidden />
        </IconButton>
      ) : null}
      {!readOnly && done && scoped === null && text.trim() &&
        <SavedMessageActions text={text} role={role} />}
      {restoring && threadId && runId ? <RestoreFilesDialog threadId={threadId} runId={runId} onClose={() => setRestoring(false)} /> : null}
      {rewinding ? (
        <ConfirmDialog
          title="Edit from here?"
          confirmLabel="Rewind"
          onClose={() => setRewinding(false)}
          onConfirm={async () => {
            if (!threadId || !runId) return;
            await api.rewindThread(threadId, runId, restoreFiles);
            useUi.getState().setDraft(threadId, text);
            await useWorkspace.getState().refreshThread(threadId);
          }}
        >
          <p>The conversation continues from before this message. Messages from here on are hidden; the log keeps them.</p>
          <p>{engineName} goes back in its own session when it can. When it can't, it carries on in a new session and is given the earlier conversation as text.</p>
          <label className="check">
            <input
              type="checkbox"
              checked={restoreFiles}
              onChange={(event) => setRestoreFiles(event.target.checked)}
            />
            <span>Also restore files to this point</span>
          </label>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}
