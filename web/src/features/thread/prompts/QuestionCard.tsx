import { Lock, Paperclip, X } from "lucide-react";
import { Fragment, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { answerQuestion, api, pendingQuestions } from "../api";
import { ApiFailure, request } from "../../../api/client";
import type { Question, QuestionRequest } from "../../../api/types";
import type { NeedsYouList } from "../../../generated/NeedsYouList";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnectionKind } from "../../../product/state/connection";
import { Button } from "../../../ui/controls";
import { Markdown } from "../../content";

const POLL_MS = 1500;

const normalizeLabel = (text: string) => text.trim().toLowerCase().replace(/\s+/g, " ");

function isOtherHeaderOf(prevHeader: string, candHeader: string): boolean {
  const base = normalizeLabel(prevHeader);
  const cand = normalizeLabel(candHeader);
  if (!base || !cand.startsWith(base)) return false;
  const suffix = cand.slice(base.length).trim();
  return /^(?:\(\s*other\s*\)|\[\s*other\s*\]|[-–—:]\s*other)$/.test(suffix);
}

function isOtherIdOf(prevId: string, candId: string): boolean {
  const base = prevId.trim().toLowerCase();
  const cand = candId.trim().toLowerCase();
  return Boolean(base) && (cand === `${base}_other` || cand === `${base}__other` || cand === `${base}-other`);
}

const OTHER_PROMPT_RE = /^(?:type|enter|write|specify)\s+your\s+own\s+answer\.?$/;

function isCompanionOtherQuestion(prev: Question, candidate: Question): boolean {
  if (prev.options.length === 0 || prev.secret) return false;
  if (candidate.options.length > 0 || candidate.secret) return false;
  if (isOtherHeaderOf(prev.header, candidate.header)) return true;
  const candHeader = normalizeLabel(candidate.header);
  if (isOtherIdOf(prev.id, candidate.id) && (candHeader === "" || candHeader === "other")) return true;
  return (candHeader === "" || candHeader === "other") && OTHER_PROMPT_RE.test(normalizeLabel(candidate.question));
}

type CollapsedQuestions = {
  visible: Question[];
  companionParent: Map<string, Question>;
  pairedPrimaries: Set<string>;
};

/**
 * Collapses a companion "(other)" free-text question into its immediately preceding choice question
 * while preserving the companion mapping so both question IDs are populated on submission.
 */
function collapseCompanionOtherQuestions(questions: readonly Question[]): CollapsedQuestions {
  const visible: Question[] = [];
  const companionParent = new Map<string, Question>();
  const pairedPrimaries = new Set<string>();
  let pendingPrimary: number | null = null;

  for (const question of questions) {
    if (pendingPrimary !== null) {
      const primary = visible[pendingPrimary]!;
      if (isCompanionOtherQuestion(primary, question)) {
        companionParent.set(question.id, primary);
        pairedPrimaries.add(primary.id);
        if (!primary.allow_other) {
          visible[pendingPrimary] = { ...primary, allow_other: true };
        }
        pendingPrimary = null;
        continue;
      }
    }
    visible.push(question);
    pendingPrimary = question.options.length > 0 && !question.secret ? visible.length - 1 : null;
  }

  return { visible, companionParent, pairedPrimaries };
}

/** What a crew worker's card says in place of a question the service's secret scan refused to show. */
export const HIDDEN_QUESTION = "Hidden: it looked like a key or a token.";

/**
 * Whether the service hid this worker's question (`question_hidden` on its needs-you item, the one whose `thread_id` is this
 * thread). A service without Crew answers 404 and has hidden nothing. Any other failure reads as hidden: the text of a
 * question that could not be checked is never drawn.
 */
async function questionHidden(threadId: string, signal: AbortSignal): Promise<boolean> {
  try {
    const list = await request<NeedsYouList>("GET", "/api/crew/needs-you", undefined, signal);
    return list.items.some((item) => item.kind === "task_needs_person" && item.thread_id === threadId && item.question_hidden);
  } catch (failure) {
    if (failure instanceof ApiFailure && failure.status === 404) return false;
    if (signal.aborted) throw failure;
    return true;
  }
}

const choiceKeyOf = (index: number): string =>
  index < 26 ? String.fromCharCode(65 + index) : String(index + 1);

function QuestionRow({
  question,
  picked,
  other,
  plain,
  onPick,
  onOther,
}: {
  question: Question;
  picked: readonly string[];
  other: string;
  /** The question is another party's text: drawn as plain characters, never as Markdown. */
  plain: boolean;
  onPick(labels: string[]): void;
  onOther(text: string): void;
}) {
  return (
    <fieldset className="question">
      <legend className={question.header ? undefined : "sr-only"}>{question.header || question.question}</legend>
      {plain ? <p>{question.question}</p> : <Markdown text={question.question} remoteImages="link" />}
      <div className="question-options" data-inline-choices="abc">
        {question.options.map((option, at) => {
          const on = picked.includes(option.label);
          const keycap = choiceKeyOf(at);
          return (
            <button
              key={option.label}
              type="button"
              aria-pressed={on}
              data-option={at + 1}
              data-option-key={keycap.toLowerCase()}
              onClick={() =>
                onPick(
                  question.multi_select
                    ? on
                      ? picked.filter((label) => label !== option.label)
                      : [...picked, option.label]
                    : [option.label],
                )
              }
            >
              <kbd className="question-key" aria-hidden>
                {keycap}
              </kbd>
              <strong>{option.label}</strong>
              {option.description ? <span>{option.description}</span> : null}
            </button>
          );
        })}
      </div>
      {question.allow_other || question.options.length === 0 ? (
        question.secret ? (
          <span className="question-secret">
            <Lock size={14} aria-hidden />
            <input
              type="password"
              aria-label={question.question}
              placeholder="Answer, not stored"
              value={other}
              autoComplete="off"
              onChange={(event) => onOther(event.target.value)}
            />
          </span>
        ) : (
          <input
            type="text"
            aria-label={question.question}
            placeholder="Other answer"
            value={other}
            autoComplete="off"
            onChange={(event) => onOther(event.target.value)}
          />
        )
      ) : null}
    </fieldset>
  );
}

function QuestionAttachControl({
  question,
  uploading,
  disabled,
  onAttach,
}: {
  question: Question;
  uploading: boolean;
  disabled: boolean;
  onAttach(file: File): void;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  return (
    <>
      <input
        ref={inputRef}
        type="file"
        hidden
        aria-label={`Attach a file to ${question.question}`}
        disabled={disabled}
        onChange={(event) => {
          const file = event.currentTarget.files?.[0];
          event.currentTarget.value = "";
          if (file) onAttach(file);
        }}
      />
      <button
        type="button"
        className="question-attach"
        disabled={disabled}
        onClick={() => inputRef.current?.click()}
      >
        <Paperclip size={12} aria-hidden />
        {uploading ? "Attaching..." : "Attach a file"}
      </button>
    </>
  );
}

/**
 * The engine is waiting on an answer. Dismissing tells it no answer is coming.
 *
 * A crew worker's thread passes `worker`: its own bar stands where the card is while nothing is asked, and the question is the
 * worker's text, so it is drawn as plain characters and, when the service hid it, as one line saying so with a masked answer box.
 */
export function QuestionCard({ threadId, waiting, worker }: { threadId: string; waiting: boolean; worker?: { bar: ReactNode } }) {
  const list = useAsync(`questions:${threadId}:${waiting}`, (signal) =>
    waiting ? pendingQuestions(threadId, signal) : Promise.resolve([]),
  );
  const first = list.data?.[0];
  /** What the service said about one request's text; a verdict is only ever read for the request it was asked about. */
  const [verdict, setVerdict] = useState<{ request: string; hidden: boolean } | null>(null);
  const checking = worker !== undefined ? first?.id : undefined;
  useEffect(() => {
    if (checking === undefined) return;
    const abort = new AbortController();
    questionHidden(threadId, abort.signal).then(
      (hidden) => setVerdict({ request: checking, hidden }),
      () => undefined,
    );
    return () => abort.abort();
  }, [threadId, checking]);
  const { reload } = list;
  useEffect(() => {
    if (!waiting) return;
    const timer = setInterval(reload, POLL_MS);
    return () => clearInterval(timer);
  }, [waiting, reload]);

  const more = (list.data?.length ?? 0) - 1;
  const hidden = worker !== undefined && verdict?.hidden === true;
  const open = worker && first && verdict?.request !== first.id
    ? undefined
    : first && hidden
      ? {
          ...first,
          questions: first.questions.map((question) => ({
            ...question,
            header: "",
            question: HIDDEN_QUESTION,
            options: [],
            multi_select: false,
            allow_other: true,
            secret: true,
          })),
        }
      : first;
  const requestKey = open ? JSON.stringify([threadId, open.run_id, open.id]) : null;
  const headingRef = useRef<HTMLParagraphElement>(null);
  const focusInsideRef = useRef(false);
  const lastRequestRef = useRef<{ threadId: string; key: string } | null>(null);
  const settledRequestKeyRef = useRef<string | null>(null);
  const [replacementNotice, setReplacementNotice] = useState<{ key: string; count: number } | null>(null);

  useLayoutEffect(() => {
    if (!first) {
      lastRequestRef.current = null;
      settledRequestKeyRef.current = null;
      focusInsideRef.current = false;
      setReplacementNotice(null);
      return;
    }
    if (!requestKey) return;
    const prev = lastRequestRef.current;
    lastRequestRef.current = { threadId, key: requestKey };
    if (prev && prev.threadId === threadId && prev.key !== requestKey) {
      const active = document.activeElement;
      const focusLost =
        !active ||
        active === document.body ||
        active === document.documentElement ||
        !active.isConnected;
      const hadFocus = focusInsideRef.current;
      const settled = settledRequestKeyRef.current === prev.key;
      if (settled) settledRequestKeyRef.current = null;
      focusInsideRef.current = false;
      if (hadFocus && focusLost) headingRef.current?.focus();
      if (settled) {
        setReplacementNotice(null);
      } else {
        setReplacementNotice((current) => ({ key: requestKey, count: (current?.count ?? 0) + 1 }));
      }
    } else if (!prev || prev.threadId !== threadId) {
      setReplacementNotice(null);
    }
  }, [threadId, first, requestKey]);

  if (!open || !requestKey) return worker ? <>{worker.bar}</> : null;

  // Question IDs can repeat across requests. Keep the entire draft and its
  // in-flight callbacks attached to the exact request the person reviewed.
  return (
    <>
      <span className="sr-only" role="status" aria-live="polite">
        {replacementNotice?.key === requestKey
          ? `New question from the agent. Previous draft was cleared.${replacementNotice.count % 2 === 0 ? "\u00a0" : ""}`
          : ""}
      </span>
      <QuestionForm
        key={requestKey}
        threadId={threadId}
        open={open}
        more={more}
        plain={worker !== undefined}
        reload={reload}
        headingRef={headingRef}
        onFocusInsideChange={(inside) => { focusInsideRef.current = inside; }}
        onSettled={() => { settledRequestKeyRef.current = requestKey; }}
      />
    </>
  );
}

function QuestionForm({ threadId, open, more, plain, reload, headingRef, onFocusInsideChange, onSettled }: {
  threadId: string;
  open: QuestionRequest;
  more: number;
  plain: boolean;
  reload: () => void;
  headingRef: RefObject<HTMLParagraphElement | null>;
  onFocusInsideChange: (inside: boolean) => void;
  onSettled: () => void;
}) {
  const connection = useConnectionKind();
  const [picked, setPicked] = useState<Record<string, string[]>>({});
  const [others, setOthers] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Files carried by a custom answer, kept per question. */
  const [files, setFiles] = useState<Record<string, { id: string; name: string }[]>>({});
  const [uploading, setUploading] = useState<string | null>(null);

  const { visible, companionParent, pairedPrimaries } = collapseCompanionOtherQuestions(open.questions);
  const answers = Object.fromEntries(
    open.questions.map((question) => {
      const parent = companionParent.get(question.id);
      if (parent) {
        const typed = others[parent.id]?.trim();
        return [question.id, typed ? [typed] : []];
      }
      const typed = others[question.id]?.trim();
      const selected = picked[question.id] ?? [];
      if (typed && !question.allow_other && pairedPrimaries.has(question.id)) {
        return [question.id, selected];
      }
      return [question.id, [...selected, ...(typed ? [typed] : [])]];
    }),
  );
  const complete = visible.every((question) => (picked[question.id]?.length ?? 0) > 0 || Boolean(others[question.id]?.trim()));
  const finish = async (path: string, body?: unknown) => {
    if (connection || busy) return;
    setBusy(true);
    setError(null);
    try {
      await answerQuestion(open.id, path, body);
      onSettled();
      setPicked({});
      setOthers({});
      setFiles({});
      reload();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
    }
  };
  const attach = async (questionId: string, file: File) => {
    setUploading(questionId);
    setError(null);
    try {
      const kept = await api.uploadAttachment(threadId, file);
      setFiles((current) => ({
        ...current,
        [questionId]: [...(current[questionId] ?? []), { id: kept.id, name: kept.name }],
      }));
    } catch (failure) {
      setError(`Couldn't attach that file. ${toFailure(failure).message}`);
    } finally {
      setUploading(null);
    }
  };
  const keptFiles = Object.fromEntries(
    Object.entries(files)
      .filter(([, list]) => list.length > 0)
      .map(([questionId, list]) => [questionId, list.map((entry) => entry.id)]),
  );

  return (
    <section
      className="question-card"
      aria-label="Question from the agent"
      tabIndex={-1}
      onFocusCapture={() => onFocusInsideChange(true)}
      onBlurCapture={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
          onFocusInsideChange(false);
        }
      }}
      onKeyDown={(event) => {
        const target = event.target as HTMLElement;
        if (target.closest("select, textarea, input:not([type=radio]):not([type=checkbox]), [data-question-heading]")) return;
        if (event.metaKey || event.ctrlKey || event.altKey) return;
        if (/^[1-9]$/.test(event.key)) {
          const group = target.closest("fieldset") ?? event.currentTarget.querySelector("fieldset");
          const option = group?.querySelector<HTMLButtonElement>(`button[data-option="${event.key}"]`);
          if (option) {
            event.preventDefault();
            option.click();
          }
          return;
        }
        if (/^[a-zA-Z]$/.test(event.key)) {
          const group = target.closest("fieldset") ?? event.currentTarget.querySelector("fieldset");
          const option = group?.querySelector<HTMLButtonElement>(`button[data-option-key="${event.key.toLowerCase()}"]`);
          if (option) {
            event.preventDefault();
            option.click();
          }
          return;
        }
        // Enter submits only from the panel itself, its fieldset or a radio or checkbox option;
        // on a link, button or select it keeps its own meaning.
        const own =
          target === event.currentTarget ||
          target.tagName === "FIELDSET" ||
          (target instanceof HTMLInputElement && (target.type === "radio" || target.type === "checkbox"));
        if (event.key === "Enter" && own && complete && !busy && uploading === null) {
          event.preventDefault();
          void finish("answer", {
            answers,
            ...(Object.keys(keptFiles).length > 0 ? { attachments: keptFiles } : {}),
          });
        }
      }}
    >
      <p ref={headingRef} className="ask-label" data-question-heading tabIndex={-1}>
        <span className="status-dot" aria-hidden />
        The agent asks
        {more > 0 ? <span className="ask-more"> first (and {more} more)</span> : null}
      </p>
      {visible.map((question) => (
        <Fragment key={question.id}>
        <QuestionRow
          question={question}
          picked={picked[question.id] ?? []}
          other={others[question.id] ?? ""}
          plain={plain}
          onPick={(labels) => {
            setPicked((current) => ({ ...current, [question.id]: labels }));
            setOthers((current) => ({ ...current, [question.id]: "" }));
          }}
          onOther={(text) => {
            setOthers((current) => ({ ...current, [question.id]: text }));
            if (text.trim()) setPicked((current) => ({ ...current, [question.id]: [] }));
          }}
        />
        {(question.allow_other || question.options.length === 0) && !question.secret ? (
          <div className="question-files">
            {(files[question.id] ?? []).map((entry) => (
              <span key={entry.id} className="question-file">
                {entry.name}
                <button
                  type="button"
                  aria-label={`Remove ${entry.name}`}
                  onClick={() =>
                    setFiles((current) => ({
                      ...current,
                      [question.id]: (current[question.id] ?? []).filter((kept) => kept.id !== entry.id),
                    }))
                  }
                >
                  <X size={12} aria-hidden />
                </button>
              </span>
            ))}
            <QuestionAttachControl
              question={question}
              uploading={uploading === question.id}
              disabled={uploading !== null || !!connection}
              onAttach={(file) => void attach(question.id, file)}
            />
          </div>          ) : null}
        </Fragment>
      ))}
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
      {connection ? <p className="field-error" role="status">Reconnect to answer.</p> : null}
      <div className="question-actions">
        <Button small tone="quiet" disabled={busy || !!connection} onClick={() => void finish("dismiss")}>
          Dismiss
        </Button>
        <Button
          small
          tone="primary"
          disabled={busy || !!connection || !complete || uploading !== null}
          onClick={() =>
            void finish("answer", {
              answers,
              ...(Object.keys(keptFiles).length > 0 ? { attachments: keptFiles } : {}),
            })
          }
        >
          Submit answers
        </Button>
      </div>
    </section>
  );
}
