import { useEffect, useRef, useState, type FormEvent } from "react";
import { Button, Field } from "../../../../ui/controls";
import { useAnswer, useAnswerErrors } from "./answer";
import type { AttentionEntry } from "./store";

const SENT_AS_TYPED = "Sent to the terminal as typed text, then Enter. It is not a message to the engine, and the thread does not keep it.";

/** The words of a refused answer, next to the item. */
export function AnswerError({ id }: { id: string }) {
  const message = useAnswerErrors((state) => state.errors.get(id));
  return message ? <p className="ta-error" role="alert">{message}</p> : null;
}

/**
 * The actions of one waiting item (attention-answer, attention-answer-yesno). A yes or no question offers Yes and No, a question that
 * takes text offers Answer here, which opens a one-line field, and a secret is drawn as before (attention-password: Open terminal and
 * Dismiss, no field, no Yes or No). What is typed is sent as
 * typed and kept nowhere on this side.
 */
export function AnswerActions({ entry, onOpen, onDismiss }: { entry: AttentionEntry; onOpen(): void; onDismiss(): void }) {
  const { busy, send } = useAnswer(entry);
  const [typing, setTyping] = useState(false);
  const [text, setText] = useState("");
  const working = busy !== null;
  const field = useRef<HTMLInputElement>(null);
  const form = useRef<HTMLFormElement>(null);
  const answerButton = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef(false);
  useEffect(() => {
    if (typing) {
      field.current?.focus();
    } else if (restoreFocus.current) {
      restoreFocus.current = false;
      const active = document.activeElement;
      if (!active || active === document.body || active === document.documentElement) {
        answerButton.current?.focus();
      }
    }
  }, [typing]);
  const cancel = () => {
    const active = document.activeElement;
    restoreFocus.current = !active || active === document.body || active === document.documentElement || Boolean(form.current?.contains(active));
    setTyping(false);
    setText("");
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (text.trim() === "") return;
    if (await send({ text }, "text")) {
      setText("");
      setTyping(false);
    }
  };
  if (entry.kind === "question" && typing) {
    return (
      <form
        ref={form}
        className="ta-form"
        onSubmit={(event) => void submit(event)}
        onKeyDown={(event) => {
          if (event.key !== "Escape" || working) return;
          event.preventDefault();
          event.stopPropagation();
          cancel();
        }}
      >
        <Field label="Type what you would type in the terminal" hint={SENT_AS_TYPED}>
          {(props) => <input {...props} className="ta-input" type="text" autoComplete="off" ref={field} value={text} disabled={working} onChange={(event) => setText(event.target.value)} />}
        </Field>
        <div className="ta-acts">
          <Button type="submit" tone="primary" busy={busy === "text"} disabled={working || text.trim() === ""}>Send to the terminal</Button>
          <Button tone="quiet" disabled={working} onClick={cancel}>Cancel</Button>
        </div>
      </form>
    );
  }
  return (
    <>
      <div className="ta-acts">
        {entry.kind === "yes_no" ? (
          <>
            <Button tone="primary" busy={busy === "yes"} disabled={working} onClick={() => void send({ yes_no: "yes" }, "yes")}>Yes</Button>
            <Button busy={busy === "no"} disabled={working} onClick={() => void send({ yes_no: "no" }, "no")}>No</Button>
          </>
        ) : null}
        {entry.kind === "question" ? <Button ref={answerButton} tone="primary" disabled={working} onClick={() => setTyping(true)}>Answer here</Button> : null}
        <Button onClick={onOpen}>Open terminal</Button>
        <Button tone="quiet" onClick={onDismiss}>Dismiss</Button>
        {entry.kind !== "yes_no" ? (
          <span className="ta-told">Told you at {new Date(entry.toldAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</span>
        ) : null}
      </div>
      {entry.kind === "yes_no" ? <p className="ta-hint">Sent to the terminal as y or n</p> : null}
    </>
  );
}
