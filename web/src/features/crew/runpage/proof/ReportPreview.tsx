import { useMemo, useRef, useState, type ReactNode } from "react";
import { saveTextFile } from "../../../../lib/download";
import { Button } from "../../../../ui/controls";
import { hasDesktopSave } from "../hostSave";
import { fileNameOf, runPageHtml, type Include, type RunPageModel } from "../runExport";
import { reportTitle, runPageJson, runReportSummary } from "./runReport";

interface ReportProps {
  model: RunPageModel;
  include: Include;
}

export function ReportPreview({ model, include, children }: ReportProps & { children: ReactNode }) {
  const report = runReportSummary(model);
  const blockers = model.findings.filter((item) => item.blocks);
  const next = report.outcome === "Historical" ? "Check the current revision before relying on this result."
    : blockers.length ? "Review the blocking findings."
    : report.outcome === "In progress" ? "Wait for the run to finish."
    : report.outcome === "Passed" ? "Review the evidence before sharing."
    : "Review the checks and any missing evidence.";
  const missing = model.notVerified ?? [];
  return (
    <section className="rp-report" aria-label="Report summary">
      <header>
        <strong>{reportTitle(model, include)}</strong>
        <small>{report.owner || "Owner not recorded"} · {report.commit?.slice(0, 7) ?? "Commit not recorded"} · {model.madeAt}</small>
      </header>
      <p className={"rp-proof-banner " + (report.outcome === "Passed" ? "rp-proof-banner-muted" : "rp-proof-banner-warn")}>
        <b>{report.outcome}</b>
        {blockers.length > 0 && <span> · {blockers.length} blocking {blockers.length === 1 ? "finding" : "findings"}</span>}
      </p>
      <p>{include.findings && blockers[0] ? blockers[0].claim + " " : ""}{next}</p>
      <p><b>Not verified</b> · {missing[0] ?? "Nothing recorded."}{missing.length > 1 ? " +" + (missing.length - 1) + " more" : ""}</p>
      <details>
        <summary>Technical details</summary>
        <dl>
          <dt>Owner</dt><dd>{report.owner || "Not recorded"}</dd>
          <dt>Commit</dt><dd>{report.commit ?? "Not recorded"}</dd>
          <dt>Published head</dt><dd>{report.publishedHead ?? "Not recorded"}</dd>
          <dt>Proof head</dt><dd>{report.proofHead ?? "Not recorded"}</dd>
          <dt>Current head</dt><dd>{report.currentHead ?? "Not recorded"}</dd>
        </dl>
        {missing.length > 1 && <details>
          <summary>Not verified · {missing.length}</summary>
          <ul>{missing.map((item, index) => <li key={index}>{item}</li>)}</ul>
        </details>}
        {include.checks && model.checkList?.map((check, index) => (
          <details key={index}>
            <summary>{check.command} · {check.outcome}</summary>
            <p>{check.proves}</p>
            {check.evidence.map((line, at) => <p key={at}>{line}</p>)}
          </details>
        ))}
        {include.findings && model.findings.map((item, index) => (
          <details key={index}>
            <summary>{item.where} · {item.status}</summary>
            <p>{item.claim} · {item.who}</p>
          </details>
        ))}
        {children}
      </details>
      <small>{!include.prompt && !include.diff ? "Prompt and diff excluded. " : !include.prompt ? "Prompt excluded. " : !include.diff ? "Diff excluded. " : ""}Secrets hidden.</small>
    </section>
  );
}

export function ReportActions({ model, include }: ReportProps) {
  const frame = useRef<HTMLIFrameElement>(null);
  const [ready, setReady] = useState(false);
  const [note, setNote] = useState("");
  const desktop = hasDesktopSave();
  const html = useMemo(() => runPageHtml(model, include), [model, include]);
  const exportJson = async () => {
    try {
      const text = runPageJson(model, include);
      if (desktop) await navigator.clipboard.writeText(text);
      else saveTextFile(fileNameOf(reportTitle(model, include)).replace(/\.html$/, ".json"), text, "application/json;charset=utf-8");
      setNote(desktop ? "JSON copied." : "Download started.");
    } catch {
      setNote(desktop ? "Couldn’t copy JSON." : "Couldn’t save JSON.");
    }
  };
  return (
    <>
      {note && <small role="status">{note}</small>}
      {typeof window.print === "function" && (
        <>
          <iframe ref={frame} className="rp-print" tabIndex={-1} aria-hidden="true" title="Print report"
            sandbox="allow-same-origin allow-modals" srcDoc={html} onLoad={() => setReady(true)} />
          <Button disabled={!ready} onClick={(event) => {
            try {
              frame.current?.contentWindow?.print();
            } catch {
              setNote("Couldn’t open Print.");
            }
            event.currentTarget.focus();
          }}>Print</Button>
        </>
      )}
      {(!desktop || typeof navigator.clipboard?.writeText === "function") && (
        <Button onClick={() => void exportJson()}>{desktop ? "Copy JSON" : "Save JSON"}</Button>
      )}
    </>
  );
}
