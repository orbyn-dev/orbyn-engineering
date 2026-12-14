import { dependencyLabel } from "../../../lib/sessionPlanSteps";
import { useRef, useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { Button } from "../../../ui/controls";
import { freshForkSteps, parseFork } from "../session-plan/planForkFormat";
import { planTitle } from "./proposedPlan";

const LIMIT = 65536;

async function readMarkdown(file: File) {
  if (!/\.(md|markdown)$/i.test(file.name)) throw new Error("Choose a .md or .markdown file.");
  if (file.size > LIMIT) throw new Error("Choose a Markdown file no larger than 64 KiB.");
  const bytes = await new Promise<ArrayBuffer>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = reader.onabort = () => reject(new Error("Couldn’t read the file. Choose it again."));
    reader.onload = () => resolve(reader.result as ArrayBuffer);
    reader.readAsArrayBuffer(file);
  });
  let text: string;
  try { text = new TextDecoder("utf-8", { fatal: true }).decode(bytes); }
  catch { throw new Error("Choose a UTF-8 Markdown file."); }
  if (!text.trim() || text.includes("\0")) throw new Error("Choose a non-empty Markdown text file.");
  return text;
}

/** Compare just the changed range in linear time, including intervening lines. */
function ChangedRange({ before, after }: { before: string; after: string }) {
  const a = before.split("\n"), b = after.split("\n");
  let start = 0, end = 0;
  while (start < a.length && a[start] === b[start]) start++;
  while (end < Math.min(a.length, b.length) - start && a[a.length - end - 1] === b[b.length - end - 1]) end++;
  return <div className="sp-pair">
    <div><strong>Current draft · line {start + 1}</strong><div className="sp-source">{a.slice(start, a.length - end).join("\n") || "(empty)"}</div></div>
    <div><strong>Selected file · line {start + 1}</strong><div className="sp-source">{b.slice(start, b.length - end).join("\n") || "(empty)"}</div></div>
  </div>;
}

export function PlanImport({ draft, pinned, onChange }: {
  draft: SessionPlan; pinned: string | undefined; onChange(next: SessionPlan): void;
}) {
  const picker = useRef<HTMLInputElement>(null);
  const [preview, setPreview] = useState<{ name: string; text: string } | null>(null);
  const [error, setError] = useState("");
  const [reading, setReading] = useState(false);
  const fork = preview && pinned === undefined && !draft.id && !draft.title && !draft.markdown && !draft.constraints && !draft.steps.length
    ? parseFork(preview.text) : null;
  const choose = async (file: File) => {
    setPreview(null);
    setError("");
    setReading(true);
    try { setPreview({ name: file.name, text: await readMarkdown(file) }); }
    catch (cause) { setError(cause instanceof Error ? cause.message : "Couldn’t read the file."); }
    finally { setReading(false); }
  };
  return <>
    <input hidden type="file" ref={picker} aria-label="Local Markdown file" accept=".md,.markdown" onChange={(event) => {
      const file = event.currentTarget.files?.[0];
      event.currentTarget.value = "";
      if (file) void choose(file);
    }} />
    <div><Button small disabled={reading} onClick={() => picker.current?.click()}>
      {reading ? "Reading file…" : pinned !== undefined ? "Refresh from Markdown…" : "Import Markdown…"}
    </Button></div>
    <p className="sp-note">Choose a local file to preview a copy. The saved plan never follows file changes automatically.</p>
    {error && <p role="alert">{error}</p>}
    {preview && <section className="sp-stack" aria-label="Markdown preview">
      <strong>{preview.name}</strong>
      {draft.markdown === preview.text ? <p>This file matches the draft.</p> : <>
        {draft.markdown ? <ChangedRange before={draft.markdown} after={preview.text} /> : <div className="sp-source">{preview.text}</div>}
        {pinned !== undefined && pinned !== draft.markdown && <details><summary>Compare with saved copy</summary>
          {pinned === preview.text ? <p>This file matches the saved copy.</p> : <ChangedRange before={pinned} after={preview.text} />}
        </details>}
        {fork && <section className="sp-stack" aria-label="Fork fields">
          <strong>{fork.title}</strong>
          <div className="sp-source">Constraints · {fork.constraints || "None"}</div>
          <ol>{fork.steps.map((step, i) => <li key={i}>{step.title}
            {step.acceptance && <div className="sp-source">Acceptance check · {step.acceptance}</div>}
            {!!step.depends_on?.length && <p className="sp-note">{dependencyLabel(fork.steps, step)}</p>}</li>)}</ol>
          <p className="sp-note">All steps start open. Review the draft before attaching it.</p>
          <div><Button onClick={() => {
            onChange({ ...fork, steps: freshForkSteps(fork.steps) });
            setPreview(null);
          }}>Use fork with checklist</Button></div>
        </section>}
        <p className="sp-note">{fork ? "Use file in draft copies only the Markdown." : "Only Markdown changes."} The checklist and constraints stay as written.</p>
        <div><Button onClick={() => {
          onChange({ ...draft, title: draft.title.trim() || planTitle(preview.text) || preview.name.replace(/\.[^.]+$/, ""), markdown: preview.text });
          setPreview(null);
        }}>Use file in draft</Button></div>
      </>}
      <div><Button small tone="quiet" onClick={() => setPreview(null)}>Dismiss preview</Button></div>
    </section>}
  </>;
}
