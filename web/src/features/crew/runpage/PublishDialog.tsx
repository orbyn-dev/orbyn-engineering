import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Dialog } from "../../../ui/Dialog";
import { Button } from "../../../ui/controls";
import { tabbables } from "../../../ui/focusReturn";
import { CHOICES, DEFAULT_CHOICES, kb, sizesOf, type Choice } from "./publishChoices";
import { hasDiff, runPageMarkdown, type Include, type RunPageModel } from "./runExport";
import { useReceipt } from "./proof/usePublication";
import { ReportActions, ReportPreview } from "./proof/ReportPreview";

interface Props {
  taskId: string;
  model: RunPageModel;
  pull: number | null;
  /** A file was saved on this device, so the comment carries that one line and never a path. */
  saved: boolean;
  onSave(chosen: Include, preview: boolean): void;
  onCopy(chosen: Include): void;
  onBack?(): void;
  onClose(): void;
}

const WORDS: Record<Choice, { name: string; note: string; off: string; unavailable?: string }> = {
  plan: {
    name: "Plan",
    note: "The worker’s plan steps, with engine and state.",
    off: "Off.",
    unavailable: "No plan was reported.",
  },
  route: { name: "Route", note: "Which engine ran this task.", off: "Off." },
  checks: { name: "Checks", note: "Commands, exit codes and durations.", off: "Off." },
  findings: { name: "Findings", note: "Confirmed and dropped, with evidence.", off: "Off." },
  diff: {
    name: "Diff",
    note: "Changed files and line counts from this checkout.",
    off: "Off.",
    unavailable: "No diff is available for this task.",
  },
  prompt: {
    name: "Prompt",
    note: "Your words, quoted.",
    off: "Off. It can hold private context.",
    unavailable: "No prompt was saved for this task.",
  },
};

const DIFF_ABSENT: Record<string, string> = {
  no_checkout: "This task has no checkout, so there is no diff.",
  no_base: "The commit this task started from is not recorded, so there is no diff.",
  unreadable: "The checkout diff could not be read.",
};

function unavailableOf(model: RunPageModel, part: Choice): string | undefined {
  if (part === "diff") {
    if (model.diff && model.diff.filesTotal === 0 && model.diff.files.length === 0) {
      return "No files changed in this checkout.";
    }
    if (model.diffAbsent && DIFF_ABSENT[model.diffAbsent]) return DIFF_ABSENT[model.diffAbsent];
  }
  return WORDS[part].unavailable;
}

/** The count a section is drawn with in the preview. */
function countOf(model: RunPageModel, part: Choice): string {
  if (part === "plan" && model.plan && model.plan.length > 0) {
    return `, ${model.plan.length} ${model.plan.length === 1 ? "step" : "steps"}`;
  }
  if (part === "checks") return model.checkList ? `, ${model.checkList.length}` : "";
  if (part === "findings") return `, ${model.findings.length + model.findingsOmitted}`;
  if (part === "diff" && hasDiff(model.diff)) {
    const n = model.diff.filesTotal;
    return `, ${n} ${n === 1 ? "file" : "files"}`;
  }
  return "";
}

/**
 * Frames `runpage-publish-menu` and `runpage-publish-preview`: Save as file and Copy PR comment both open this panel, which
 * chooses what a reader will see and previews it section by section before anything is written or copied. Nothing is
 * uploaded. The result is always in and secrets are always hidden, so both are drawn locked with their reason.
 */
export function PublishDialog({ taskId, model, pull, saved, onSave, onCopy, onBack, onClose }: Props) {
  // A background read can replace a receipt even at the same commit. Ignore
  // only the time this client formatted it. Never export a replacement.
  const receipt = useReceipt(taskId, pull, model);
  const [opened, setOpened] = useState<string | null>(receipt);
  if (opened !== null && opened !== receipt) setOpened(null);
  const [chosen, setChosen] = useState<Include>(DEFAULT_CHOICES);
  const [view, setView] = useState<"choose" | "preview">("choose");
  const dialogId = useId();
  const prevView = useRef(view);
  useLayoutEffect(() => {
    if (prevView.current === view) return;
    prevView.current = view;
    const dialog = document.getElementById(dialogId);
    if (!dialog) return;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && active !== dialog && dialog.contains(active)) return;
    const target = view === "preview" ? ".dialog-foot button" : "[data-report-preview-open]";
    (dialog.querySelector<HTMLElement>(target) ?? tabbables(dialog)[0])?.focus();
  }, [dialogId, view]);
  const hasPlan = model.plan != null && model.plan.length > 0;
  const hasRunDiff = hasDiff(model.diff);
  const hasPrompt = model.prompt != null;
  const effective = useMemo<Include>(
    () => ({
      plan: chosen.plan && hasPlan,
      route: chosen.route,
      checks: chosen.checks,
      findings: chosen.findings,
      diff: chosen.diff && hasRunDiff,
      prompt: chosen.prompt && hasPrompt,
    }),
    [chosen, hasPlan, hasRunDiff, hasPrompt],
  );
  const available = (part: Choice): boolean =>
    part === "plan" ? hasPlan : part === "diff" ? hasRunDiff : part === "prompt" ? hasPrompt : true;
  const sizes = useMemo(() => sizesOf(model, effective), [model, effective]);
  if (opened !== receipt) return (
    <Dialog id={dialogId} title="Save or copy this run" onClose={onClose} footer={<Button onClick={onClose}>Close</Button>}>
      <p role="alert">This revision is unavailable.</p>
    </Dialog>
  );
  const actions = (save: string) => (
    <>
      {view === "preview" ? <Button key="back" onClick={() => { onBack?.(); setView("choose"); }}>Back</Button> : <Button key="cancel" onClick={onClose}>Cancel</Button>}
      <Button onClick={() => onCopy(effective)}>Copy PR comment</Button>
      {view === "preview" && <ReportActions model={model} include={effective} />}
      <Button tone="primary" onClick={() => onSave(effective, view === "preview")}>{save}</Button>
    </>
  );

  if (view === "preview") {
    const left = CHOICES.filter((part) => !effective[part]).map((part) => WORDS[part].name);
    return (
      <Dialog id={dialogId} title="Preview: what is saved or copied" className="rp-dialog rp-report-dialog" onClose={onClose} footer={actions("Save as file…")}>
        <ReportPreview model={model} include={effective}>
          <div className="rp-table-wrap">
            <table className="rp-table">
              <thead><tr><th scope="col">What is saved or copied</th><th scope="col">Size</th></tr></thead>
              <tbody>
                <tr><td>Result</td><td>{kb(sizes.result)}</td></tr>
                {CHOICES.filter((part) => effective[part]).map((part) => (
                  <tr key={part}><td>{WORDS[part].name}{countOf(model, part)}</td><td>{kb(sizes[part])}</td></tr>
                ))}
                {left.length > 0 ? <tr><td><b>Not included</b><small>{left.join(", ")}</small></td><td>—</td></tr> : null}
              </tbody>
            </table>
          </div>
          <p className="rp-muted">
            {sizes.hidden === 0
              ? "No value was hidden. Keys and tokens are always hidden in the file and comment; this cannot be turned off."
              : `${sizes.hidden} ${sizes.hidden === 1 ? "value" : "values"} hidden: a key, a token or a path on this machine. ${sizes.hidden === 1 ? "It is" : "They are"} replaced by [hidden] in the file and in the comment. This cannot be turned off.`}
          </p>
          <b>The comment, as Markdown</b>
          <div className="rp-md-box">
            <pre className="rp-md" aria-label="The comment, as Markdown">{runPageMarkdown(model, pull, saved, effective)}</pre>
          </div>
          <p className="rp-muted">Save as file writes one static HTML page locally. Copy PR comment copies the Markdown to your clipboard. Neither uploads anything.</p>
        </ReportPreview>
      </Dialog>
    );
  }

  const choiceRow = (part: Choice) => {
    const isAvailable = available(part);
    const isChecked = effective[part];
    const inputId = `${dialogId}-opt-${part}`;
    return (
      <li key={part} className={`rp-opt ${isAvailable ? "" : "rp-dis"}`}>
        <input
          id={inputId}
          type="checkbox"
          aria-label={WORDS[part].name}
          checked={isChecked}
          disabled={!isAvailable}
          onChange={(event) => setChosen({ ...chosen, [part]: event.target.checked })}
        />
        <label htmlFor={inputId}>
          <b>{WORDS[part].name}</b>
          <small>{!isAvailable ? unavailableOf(model, part) : isChecked ? WORDS[part].note : WORDS[part].off}</small>
        </label>
        <span className="rp-sz">{isAvailable ? kb(sizes[part]) : ""}</span>
      </li>
    );
  };

  const resultId = `${dialogId}-opt-result`;
  const secretsId = `${dialogId}-opt-secrets`;

  return (
    <Dialog id={dialogId} title="Save or copy this run" className="rp-dialog" onClose={onClose} footer={actions("Save as file")}>
      <p className="rp-muted">Orbyn uploads nothing. Choose what a reader will see; Save as file and Copy PR comment use the same choices.</p>
      <ul className="rp-opts" aria-label="What is included">
        <li className="rp-opt">
          <input id={resultId} type="checkbox" aria-label="Result" checked disabled />
          <label htmlFor={resultId}><b>Result</b><small>Included.</small></label>
          <span className="rp-sz">{kb(sizes.result)}</span>
        </li>
        {CHOICES.map(choiceRow)}
        <li className="rp-opt">
          <input id={secretsId} type="checkbox" aria-label="Secrets hidden" checked disabled />
          <label htmlFor={secretsId}><b>Secrets hidden</b><small>Locked on: keys and tokens are always hidden, and this cannot be turned off.</small></label>
          <span className="rp-sz">{sizes.hidden} {sizes.hidden === 1 ? "value" : "values"}</span>
        </li>
      </ul>
      <div className="rp-preview-open"><Button small data-report-preview-open="" onClick={() => setView("preview")}>Preview what is saved or copied</Button></div>
    </Dialog>
  );
}
