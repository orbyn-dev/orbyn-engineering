import { questionCountSummary, type QuestionOutline, type QuestionRow } from "./questionOutline";
import "./questions.css";

export interface QuestionWorkerLink {
  botId: string;
  name: string;
}

/**
 * Shared question/answer outline used by the Explain Questions tab and the session panel's
 * Questions section. Read-only: it never answers, dismisses or re-asks. Only recorded markers,
 * advertised option labels and prompt structure appear; typed free text and secret answers never do.
 */
export function QuestionList({
  outline,
  scope = "thread",
  showSummary = true,
  resolveWorker,
  onOpenBot,
  taskExists,
  onOpenTask,
}: {
  outline: QuestionOutline;
  scope?: "thread" | "worker";
  showSummary?: boolean;
  /** Maps a question row's worker thread id to the bot that can be opened, when it is in view. */
  resolveWorker?: (workerThreadId: string) => QuestionWorkerLink | null;
  onOpenBot?: (botId: string) => void;
  /** True only when the linked task is present in the session view; unknown links stay text. */
  taskExists?: (taskId: string) => boolean;
  onOpenTask?: (taskId: string) => void;
}) {
  if (!outline.known) {
    return (
      <p className="crew-q-note">
        <b>Questions unavailable.</b> The session view did not report question rows for this {scope === "worker" ? "worker" : "thread"} yet. A missing row is never treated as no question.
      </p>
    );
  }
  if (outline.rows.length === 0) {
    return (
      <p className="crew-q-note">
        <b>No recorded engine questions</b> on {scope === "worker" ? "this worker" : "this thread or its workers"} yet.
        {" "}Injected context, retries and tool output are never treated as questions.
        {scope === "worker" ? " Questions asked on the selected thread appear in the session panel; none are attributed to this worker by guessing." : ""}
      </p>
    );
  }
  return (
    <>
      {showSummary ? <div className="crew-q-summary">{questionCountSummary(outline)}</div> : null}
      <ul className="crew-q-list" aria-label={scope === "worker" ? "Worker questions" : "Questions"}>
        {outline.rows.map((row) => (
          <QuestionItem
            key={row.key}
            row={row}
            scope={scope}
            resolveWorker={resolveWorker}
            onOpenBot={onOpenBot}
            taskExists={taskExists}
            onOpenTask={onOpenTask}
          />
        ))}
      </ul>
      <p className="crew-q-note">
        Recorded engine question requests only; injected context, retries and tool output are never treated as questions. Only advertised option labels are shown as choices; typed free text and secret answers never appear, and no answer is fabricated.
      </p>
    </>
  );
}

function QuestionItem({
  row,
  scope,
  resolveWorker,
  onOpenBot,
  taskExists,
  onOpenTask,
}: {
  row: QuestionRow;
  scope: "thread" | "worker";
  resolveWorker?: (workerThreadId: string) => QuestionWorkerLink | null;
  onOpenBot?: (botId: string) => void;
  taskExists?: (taskId: string) => boolean;
  onOpenTask?: (taskId: string) => void;
}) {
  const worker = row.workerThreadId ? resolveWorker?.(row.workerThreadId) ?? null : null;
  const canOpenWorker = Boolean(worker && onOpenBot);
  const canOpenTask = Boolean(row.taskId && taskExists?.(row.taskId) && onOpenTask);
  const showOwnThread = row.ownThread && scope === "thread";
  const hasAnyLink = Boolean(row.workerThreadId || row.taskId || showOwnThread);
  return (
    <li className="crew-q-row" data-state={row.state}>
      <div className="crew-q-head">
        <span className={"crew-q-marker " + row.tone}>{row.stateLabel}</span>
        <span className="crew-q-times">
          Asked {row.askedClock}
          {row.decidedClock
            ? " · Decided " + row.decidedClock
            : row.state === "pending" || row.state === "unknown"
              ? ""
              : " · Decided Unknown"}
        </span>
        {hasAnyLink ? (
          <span className="crew-q-links">
            {row.workerThreadId ? (
              canOpenWorker ? (
                <button type="button" className="crew-q-link" onClick={() => onOpenBot?.(worker!.botId)}>
                  Worker {worker!.name}
                </button>
              ) : (
                <span className="crew-q-meta">Worker thread {row.workerThreadId}</span>
              )
            ) : showOwnThread ? (
              <span className="crew-q-meta">Selected thread</span>
            ) : null}
            {row.taskId ? (
              canOpenTask ? (
                <button type="button" className="crew-q-link" onClick={() => onOpenTask?.(row.taskId!)}>
                  Task {row.taskId}
                </button>
              ) : (
                <span className="crew-q-meta">Task {row.taskId}</span>
              )
            ) : null}
          </span>
        ) : null}
      </div>
      <ol className="crew-q-prompts">
        {row.prompts.map((prompt) => (
          <li key={prompt.key} className="crew-q-prompt">
            {prompt.header ? <b className="crew-q-header">{prompt.header}</b> : null}
            <p className="crew-q-question">{prompt.question}</p>
            {prompt.options.length > 0 ? (
              <ul className="crew-q-options" aria-label={prompt.secret ? "Advertised options (secret prompt)" : "Advertised options"}>
                {prompt.options.map((option, index) => <li key={index}>{option}</li>)}
              </ul>
            ) : (
              <span className="crew-q-muted">No options advertised.</span>
            )}
            <div className="crew-q-flags">
              {prompt.multiSelect ? <span className="crew-q-flag">Multi-select</span> : null}
              {prompt.allowOther ? <span className="crew-q-flag">Other allowed</span> : null}
              {prompt.secret ? <span className="crew-q-flag secret">Secret · answer never shown</span> : null}
            </div>
            {prompt.secret ? (
              <small className="crew-q-muted">No answer value or choice is surfaced for this secret prompt.</small>
            ) : null}
          </li>
        ))}
      </ol>
      <div className={"crew-q-answer " + row.tone}>{row.answerText}</div>
      {row.answerNote ? <small className="crew-q-muted">{row.answerNote}</small> : null}
    </li>
  );
}
