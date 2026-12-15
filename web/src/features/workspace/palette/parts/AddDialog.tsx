import { useEffect, useRef, useState, type ReactNode } from "react";
import { toFailure } from "../../../../lib/useAsync";
import { Dialog } from "../../../../ui/Dialog";
import { NativeButton } from "../../../../ui/native";

const FIELD_ID = "add-project-field";
/** A stable id for the dialog's one error line, so the field can describe itself by it. */
const ERROR_ID = `${FIELD_ID}-error`;

/** One field, Cancel and the confirm: the design's New project and Clone dialogs. */
export function AddDialog({
  title,
  label,
  confirm,
  mono,
  hint,
  check,
  submit,
  onCancel,
}: {
  title: string;
  label: string;
  confirm: string;
  mono?: boolean;
  hint: ReactNode;
  /** What is wrong with the typed value, or null when it may be sent: an answer keeps the dialog open and sends nothing. */
  check?(value: string): string | null;
  submit(value: string): Promise<void>;
  onCancel(): void;
}) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const live = useRef(true);
  // Set on every mount: StrictMode runs mount, cleanup, mount, and a guard only cleared on cleanup would stay false.
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  const send = async () => {
    const text = value.trim();
    // The confirm is disabled while the field is empty, so an empty value never reaches this guard.
    if (!text || busy) return;
    const problem = check?.(text) ?? null;
    if (problem !== null) {
      // The dialog answers with the reason and stays open; nothing is sent and the field takes
      // the focus back, so the address can be fixed where the message points.
      setError(problem);
      field.current?.focus();
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await submit(text);
    } catch (failure) {
      if (live.current) setError(toFailure(failure).message);
    } finally {
      if (live.current) setBusy(false);
    }
  };
  return (
    <Dialog
      title={title}
      onClose={onCancel}
      busy={busy}
      className="add-project-dialog"
      footer={
        <>
          <NativeButton onClick={onCancel} disabled={busy}>
            Cancel
          </NativeButton>
          <NativeButton variant="primary" busy={busy} disabled={!value.trim()} onClick={() => void send()}>
            {confirm}
          </NativeButton>
        </>
      }
    >
      <form
        className="add-project-form"
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <label htmlFor={FIELD_ID}>{label}</label>
        <input
          id={FIELD_ID}
          ref={field}
          className={mono ? "dialog-field dialog-field-mono" : "dialog-field"}
          data-dialog-focus
          value={value}
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? ERROR_ID : undefined}
          onChange={(event) => {
            setValue(event.target.value);
            if (error !== null) setError(null);
          }}
        />
        {error ? (
          <p id={ERROR_ID} className="field-error" role="alert">
            {error}
          </p>
        ) : hint ? (
          <span className="add-project-note">{hint}</span>
        ) : null}
      </form>
    </Dialog>
  );
}
