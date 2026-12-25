import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../../api/client";
import { Field } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../ui/native";
import { libraryApi } from "./api";
import { LIMITS, type EnvSet, type Param, type ProfileGrant, type Prompt, type Workflow } from "./contract";
import { capped, confirmFromFailure, describeAppliedSets, isOneLine, plain, startValues, valueProblems, valuesBody, type RunConfirmation } from "./model";
import { RunConfirm } from "./RunConfirm";

export type UseMode = "run" | "terminal" | "composer" | "copy";

const FAILURE = new Map<string, string>([
  ["folder_untrusted", "This folder is not trusted yet. Trust it first, then run the command."],
  ["desktop_required", "Running a command needs the Orbyn desktop app."],
  ["not_found", "That item is gone. Reload the library."],
  ["invalid_input", "A value is not valid for this item. Check the fields."],
]);

type FieldInputProps = { id: string; "aria-describedby"?: string; "aria-invalid"?: boolean };

function FieldNativeSelect({
  fieldProps,
  autoFocus,
  ariaLabel,
  value,
  options,
  onChange,
}: {
  fieldProps: FieldInputProps;
  autoFocus?: boolean;
  ariaLabel: string;
  value: string;
  options: readonly { value: string; label: string }[];
  onChange(value: string): void;
}) {
  const describedBy = fieldProps["aria-describedby"];
  const invalid = fieldProps["aria-invalid"];
  useLayoutEffect(() => {
    const button = document.getElementById(fieldProps.id);
    if (!button) return;
    if (describedBy) button.setAttribute("aria-describedby", describedBy);
    else button.removeAttribute("aria-describedby");
    if (invalid) button.setAttribute("aria-invalid", "true");
    else button.removeAttribute("aria-invalid");
    if (autoFocus) button.setAttribute("data-dialog-focus", "true");
    else button.removeAttribute("data-dialog-focus");
  }, [fieldProps.id, describedBy, invalid, autoFocus]);
  return <NativeSelect id={fieldProps.id} ariaLabel={ariaLabel} value={value} options={options} onChange={onChange} />;
}

/** The words on the main button of each mode. */
const VERB: Record<UseMode, string> = { run: "Run", terminal: "Insert into the terminal line", composer: "Insert into the composer", copy: "Copy" };

/**
 * One form for using a workflow or a prompt (frames `workflow-run`, `workflow-run-error`, `workflow-insert`): a field for each parameter,
 * and the exact text the service says it will use, with every value quoted for the shell by the service. The page never builds the
 * text itself and never runs it. The main button stays off until the service has rendered the text for the values on screen (the
 * latest request wins; an older answer is dropped), and until every required parameter has a valid value.
 *
 * Run is the one Person write: one click, one request, and a second click while it is in flight does nothing. Insert into the terminal
 * line writes the text over the existing terminal socket with no newline, so nothing runs until the person presses Enter there; a
 * command of more than one line is refused for that mode, because a newline in a terminal is Enter. Parameter values here are plain
 * text, not secrets: an environment value never comes into this form.
 */
export function UseDialog({ item, kind, mode, where, sets = [], onRun, onInsert, onClose }: {
  item: Workflow | Prompt;
  kind: "workflow" | "prompt";
  mode: UseMode;
  /** Where a run goes: the thread whose checkout is open. */
  where: { thread_id: string };
  /** Personal environment sets available to select for a workflow run. */
  sets?: readonly EnvSet[];
  onRun(terminalId: string): void;
  /** For the three modes that do not call the service again: the rendered text goes where the person chose. Returns a note to show, or null. */
  onInsert(mode: Exclude<UseMode, "run">, text: string): Promise<string | null> | string | null;
  onClose(): void;
}) {
  const params: Param[] = item.params;
  const defaultSetIds = kind === "workflow" && "env_set_ids" in item ? item.env_set_ids : [];
  const [values, setValues] = useState<Record<string, string>>(() => startValues(params));
  const [selectedSetIds, setSelectedSetIds] = useState<string[]>(() => [...defaultSetIds]);
  const [text, setText] = useState<{ for: string; text: string } | null>(null);
  const [renderFailure, setRenderFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<RunConfirmation | null>(null);
  const turn = useRef(0);
  const problems = valueProblems(params, values);
  const key = JSON.stringify(valuesBody(params, values));
  const tooManySets = kind === "workflow" && mode === "run" && selectedSetIds.length > LIMITS.envSetsPerWorkflow;
  const setsChanged = selectedSetIds.length !== defaultSetIds.length || selectedSetIds.some((id, index) => id !== defaultSetIds[index]);
  const appliedEnv = kind === "workflow" && mode === "run" ? describeAppliedSets(sets, selectedSetIds) : null;

  // The service's answer for these values. Latest wins: a slow answer for older values is dropped, never shown.
  useEffect(() => {
    if (problems.size > 0) { setText(null); setRenderFailure(null); return; }
    let active = true;
    const mine = ++turn.current;
    const controller = new AbortController();
    const timer = setTimeout(() => {
      if (!active) return;
      const body = valuesBody(params, values);
      const asked = kind === "workflow"
        ? libraryApi().renderWorkflow(item.id, body, controller.signal).then((answer) => answer.command)
        : libraryApi().renderPrompt(item.id, body, controller.signal).then((answer) => answer.text);
      asked.then(
        (answer) => { if (active && mine === turn.current) { setText({ for: key, text: typeof answer === "string" ? answer : "" }); setRenderFailure(null); } },
        (error) => { if (active && mine === turn.current && !(error instanceof DOMException)) { setText(null); setRenderFailure(error instanceof ApiFailure ? plain(error.message, 160) : "Couldn’t build the text."); } },
      );
    }, 200);
    return () => { active = false; clearTimeout(timer); controller.abort(); };
  }, [key, item.id, kind]); // eslint-disable-line react-hooks/exhaustive-deps -- the values are in `key`

  const rendered = text && text.for === key ? text.text : null;
  const shown = rendered === null ? null : capped(rendered, kind === "workflow" ? 4200 : 33_000);
  const oneLine = rendered !== null && isOneLine(rendered);
  const blocked = mode === "terminal" && rendered !== null && !oneLine;
  const ready = rendered !== null && !blocked && !tooManySets && problems.size === 0 && !busy && done === null;

  // `ack` is only ever what the service named on the 409 just before, handed back by the sheet; it is never kept.
  const go = async (ack: readonly string[] = []) => {
    if (pending.current || !ready || rendered === null) return;
    pending.current = true;
    setBusy(true);
    setFailure(null);
    try {
      if (mode === "run") {
        const api = libraryApi();
        const body = valuesBody(params, values);
        const answer = setsChanged
          ? await api.runWorkflow(item.id, body, where, ack as ProfileGrant[], selectedSetIds)
          : await api.runWorkflow(item.id, body, where, ack as ProfileGrant[]);
        onRun(plain(answer.terminal_id, 60));
        setDone("Started in a terminal. Its output is there.");
      } else {
        const note = await onInsert(mode, rendered);
        if (note) setDone(note);
        else onClose();
      }
    } catch (error) {
      const asked = mode === "run" && error instanceof ApiFailure && error.code === "confirm_required" ? confirmFromFailure(error.detail) : null;
      if (asked) setConfirm(asked);
      else if (mode === "run" && error instanceof ApiFailure && error.code === "confirm_required") setFailure("This run needs a confirmation this app can’t show, so nothing was started.");
      else setFailure(error instanceof ApiFailure ? (FAILURE.get(error.code) ?? `Couldn’t finish. ${plain(error.message, 160)}`) : "Couldn’t finish. Something went wrong.");
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };

  const set = (name: string, value: string) => setValues((held) => ({ ...held, [name]: value }));
  return (
    <Dialog
      title={`${mode === "run" ? "Run" : kind === "prompt" ? "Insert" : "Use"} “${plain(item.name, 40)}”`}
      busy={busy}
      onClose={onClose}
      className="lib-dialog"
      footer={<>
        <NativeButton variant="secondary" onClick={onClose} disabled={busy}>{done ? "Close" : "Cancel"}</NativeButton>
        {done ? null : <NativeButton variant="primary" busy={busy} disabled={!ready} onClick={() => void go()}>{VERB[mode]}</NativeButton>}
      </>}
    >
      <form className="lib-form" onSubmit={(event) => { event.preventDefault(); void go(); }}>
        {params.length === 0 ? <p className="field-hint">This {kind} has no parameters.</p> : <p className="field-hint">Fill in the parameters.</p>}
        {params.map((param, at) => (
          <Field key={param.name} label={plain(param.label || param.name, 40)} error={problems.get(param.name)}>
            {(props) => param.kind === "choice" ? (
              <FieldNativeSelect
                fieldProps={props}
                autoFocus={at === 0}
                ariaLabel={plain(param.label || param.name, 40)}
                value={(Object.hasOwn(values, param.name) ? values[param.name] : "") ?? ""}
                onChange={(value) => set(param.name, value)}
                options={[
                  ...(param.required ? [] : [{ value: "", label: "Not set" }]),
                  ...(param.choices ?? []).map((choice) => ({ value: choice, label: plain(choice, 60) })),
                ]}
              />
            ) : (
              <input {...props} type="text" autoComplete="off" spellCheck={false} value={Object.hasOwn(values, param.name) ? values[param.name] : ""} data-dialog-focus={at === 0 || undefined} onChange={(event) => set(param.name, event.target.value)} />
            )}
          </Field>
        ))}
        <div className="field">
          <span className="lib-label">{kind === "workflow" ? "Command that will run" : "Text that will be inserted"}</span>
          {shown ? (
            <pre className="lib-pre" data-testid="rendered">{shown.text}{shown.cut ? "…" : ""}</pre>
          ) : problems.size > 0 ? (
            <p className="field-hint">The text can’t be built until every parameter is valid.</p>
          ) : renderFailure ? (
            <p className="field-error" role="alert">{renderFailure}</p>
          ) : (
            <p className="field-hint">Building the text…</p>
          )}
        </div>
        {kind === "workflow" && mode === "run" && sets.length > 0 ? (
          <fieldset className="lib-sets">
            <legend className="lib-label">Environment sets (up to {LIMITS.envSetsPerWorkflow}), applied for this run</legend>
            {sets.map((set) => {
              const keyList = set.keys.map((entry) => plain(entry.name, 40)).join(", ");
              return (
                <ToggleSwitch
                  className="lib-check"
                  key={set.id}
                  checked={selectedSetIds.includes(set.id)}
                  onChange={(checked) => setSelectedSetIds((held) => (checked ? [...held, set.id] : held.filter((id) => id !== set.id)))}
                  label={plain(set.name, 40)}
                  description={keyList ? `(${keyList})` : "(no variables)"}
                />
              );
            })}
            {tooManySets ? <p className="field-error" role="alert">Choose at most {LIMITS.envSetsPerWorkflow}.</p> : null}
            {appliedEnv && selectedSetIds.length > 0 ? (
              <div className="lib-env-summary" aria-label="Selected environment keys">
                {appliedEnv.setKeys.length > 0 ? (
                  <p className="field-hint">
                    Will set {appliedEnv.setKeys.length} {appliedEnv.setKeys.length === 1 ? "variable" : "variables"}:{" "}
                    <code>{appliedEnv.setKeys.map((name) => plain(name, 80)).join(", ")}</code>.
                  </p>
                ) : null}
                {appliedEnv.missingKeys.length > 0 ? (
                  <p className="field-hint">
                    {appliedEnv.missingKeys.length} {appliedEnv.missingKeys.length === 1 ? "variable has" : "variables have"} no value here:{" "}
                    <code>{appliedEnv.missingKeys.map((name) => plain(name, 80)).join(", ")}</code>.
                  </p>
                ) : null}
              </div>
            ) : null}
          </fieldset>
        ) : null}
        {kind === "workflow" && mode === "run" ? <p className="field-hint">Runs in a thread terminal; applied env values are masked in output when matched.</p> : null}
        {mode === "terminal" ? <p className="field-hint">Typed into the terminal line without Enter; nothing runs until you press Enter.</p> : null}
        {blocked ? <p className="field-error" role="alert">Multi-line commands can’t be typed into the terminal line. Use Run… or copy instead.</p> : null}
        {failure ? <p className="field-error" role="alert">{failure}</p> : null}
        {done ? <p className="lib-done" role="status">{done}</p> : null}
      </form>
      {confirm ? <RunConfirm name={item.name} confirmation={confirm} onRun={(grants) => { setConfirm(null); void go(grants); }} onClose={() => setConfirm(null)} /> : null}
    </Dialog>
  );
}
