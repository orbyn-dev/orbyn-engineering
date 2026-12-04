import { useMemo, useState } from "react";
import { Dialog } from "../../../ui/Dialog";
import { Button } from "../../../ui/controls";
import { CHOICES, DEFAULT_CHOICES, commentOf, kb, sizesOf, type Choice } from "./publishChoices";
import type { Include, RunPageModel } from "./runExport";

interface Props {
  model: RunPageModel;
  pull: number | null;
  /** A file was saved on this device, so the comment carries that one line and never a path. */
  saved: boolean;
  onSave(chosen: Include): void;
  onCopy(chosen: Include): void;
  onClose(): void;
}

const WORDS: Record<Choice, { name: string; note: string; off: string }> = {
  route: { name: "Route", note: "Which engine ran this task.", off: "Off." },
  checks: { name: "Checks", note: "Commands, exit codes and durations.", off: "Off." },
  findings: { name: "Findings", note: "Confirmed and dropped, with evidence.", off: "Off." },
  prompt: { name: "Prompt", note: "Your words, quoted.", off: "Off. It can hold private context." },
};

/** The count a section is drawn with in the preview. */
function countOf(model: RunPageModel, part: Choice): string {
  if (part === "checks") return model.checkList ? `, ${model.checkList.length}` : "";
  if (part === "findings") return `, ${model.findings.length + model.findingsOmitted}`;
  return "";
}

/**
 * Frames `runpage-publish-menu` and `runpage-publish-preview`: Save as file and Copy PR comment both open this panel, which
 * chooses what a reader will see and previews it section by section before anything is written or copied. Nothing is
 * uploaded. The result is always in and secrets are always hidden, so both are drawn locked with their reason; the plan and
 * the diff are not on this page, so they are named as Planned rather than offered. A shared link is Planned too.
 */
export function PublishDialog({ model, pull, saved, onSave, onCopy, onClose }: Props) {
  const [chosen, setChosen] = useState<Include>(DEFAULT_CHOICES);
  const [view, setView] = useState<"choose" | "preview">("choose");
  const sizes = useMemo(() => sizesOf(model, chosen), [model, chosen]);
  const available = (part: Choice): boolean => part !== "prompt" || model.prompt != null;
  const on = (part: Choice): boolean => chosen[part] && available(part);
  const effective: Include = { route: on("route"), checks: on("checks"), findings: on("findings"), prompt: on("prompt") };
  const actions = (save: string) => (
    <>
      {view === "preview" ? <Button onClick={() => setView("choose")}>Back</Button> : <Button onClick={onClose}>Cancel</Button>}
      <Button onClick={() => onCopy(effective)}>Copy PR comment</Button>
      <Button tone="primary" onClick={() => onSave(effective)}>{save}</Button>
    </>
  );

  if (view === "preview") {
    const left = [...CHOICES.filter((part) => !effective[part]).map((part) => WORDS[part].name), "Plan", "Diff"];
    return (
      <Dialog title="Preview: what is saved or copied" className="rp-dialog" onClose={onClose} footer={actions("Save as file…")}>
        <table className="rp-table">
          <thead><tr><th scope="col">What is saved or copied</th><th scope="col">Size</th></tr></thead>
          <tbody>
            <tr><td>Result</td><td>{kb(sizes.result)}</td></tr>
            {CHOICES.filter((part) => effective[part]).map((part) => (
              <tr key={part}><td>{WORDS[part].name}{countOf(model, part)}</td><td>{kb(sizes[part])}</td></tr>
            ))}
            <tr><td><b>Not included</b><small>{left.join(", ")}</small></td><td>—</td></tr>
          </tbody>
        </table>
        <p className="rp-muted">
          {sizes.hidden === 0
            ? "No value was hidden. Anything that looks like a key or a token is hidden in the file and in the comment, and this cannot be turned off."
            : `${sizes.hidden} ${sizes.hidden === 1 ? "value" : "values"} hidden: a key, a token or a path on this machine. ${sizes.hidden === 1 ? "It is" : "They are"} replaced by [hidden] in the file and in the comment. This cannot be turned off.`}
        </p>
        <b>The comment, as Markdown</b>
        <pre className="rp-md" aria-label="The comment, as Markdown">{commentOf(model, pull, saved, effective)}</pre>
        <p className="rp-muted">Save as file writes one static page to a place you choose. Copy PR comment puts the Markdown above on the clipboard; you paste it into the pull request yourself. Neither sends anything anywhere.</p>
      </Dialog>
    );
  }

  return (
    <Dialog title="Save or copy this run" className="rp-dialog" onClose={onClose} footer={actions("Save as file")}>
      <p className="rp-muted">Orbyn uploads nothing. Choose what a reader will see; Save as file and Copy PR comment use the same choices.</p>
      <ul className="rp-opts" aria-label="What is included">
        <li className="rp-opt">
          <input type="checkbox" aria-label="Result" checked disabled />
          <span><b>Result</b><small>Included.</small></span>
          <span className="rp-sz">{kb(sizes.result)}</span>
        </li>
        <li className="rp-opt rp-dis">
          <input type="checkbox" aria-label="Plan" checked={false} disabled />
          <span><b>Plan</b> <span className="rp-chip rp-planned">Planned</span><small>Nothing stores a task’s plan steps yet.</small></span>
          <span className="rp-sz" />
        </li>
        {CHOICES.map((part) => (
          <li key={part} className={`rp-opt ${available(part) ? "" : "rp-dis"}`}>
            <input
              type="checkbox"
              aria-label={WORDS[part].name}
              checked={on(part)}
              disabled={!available(part)}
              onChange={(event) => setChosen({ ...chosen, [part]: event.target.checked })}
            />
            <span>
              <b>{WORDS[part].name}</b>
              <small>{!available(part) ? "No prompt was saved for this task." : on(part) ? WORDS[part].note : WORDS[part].off}</small>
            </span>
            <span className="rp-sz">{available(part) ? kb(sizes[part]) : ""}</span>
          </li>
        ))}
        <li className="rp-opt rp-dis">
          <input type="checkbox" aria-label="Diff" checked={false} disabled />
          <span><b>Diff</b> <span className="rp-chip rp-planned">Planned</span><small>Off. It is already in the pull request.</small></span>
          <span className="rp-sz" />
        </li>
        <li className="rp-opt">
          <input type="checkbox" aria-label="Secrets hidden" checked disabled />
          <span><b>Secrets hidden</b><small>Locked on: anything that looks like a key or a token is hidden in everything saved or copied, and this cannot be turned off.</small></span>
          <span className="rp-sz">{sizes.hidden} {sizes.hidden === 1 ? "value" : "values"}</span>
        </li>
        <li className="rp-opt rp-dis">
          <input type="checkbox" aria-label="Share a link" checked={false} disabled />
          <span><b>Share a link</b> <span className="rp-chip rp-planned">Planned</span><small>A hosted page anyone can open.</small></span>
          <span className="rp-sz" />
        </li>
      </ul>
      <div><Button small onClick={() => setView("preview")}>Preview what is saved or copied</Button></div>
    </Dialog>
  );
}
