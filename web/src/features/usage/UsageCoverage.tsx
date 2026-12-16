import { useState } from "react";
import type { UsageReport, UsageRequestPage } from "../../api/types";
import { coverageNotes, formatCount, readRequestPage } from "./usageReadings";
import { ReadingTag } from "./UsageParts";

/**
 * Coverage & partial history (usage-coverage): what is measured, estimated, unknown or
 * unavailable, and which caveats the report carries. The reference rows match the frame copy;
 * live counts and notes come from the report and request rows.
 */
export function UsageCoverage({ report, requests, only, nameOf }: { report: UsageReport; requests: UsageRequestPage | null; only: string | null; nameOf(engine: string): string }) {
  const [open, setOpen] = useState(false);
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const requestsReading = readRequestPage(requests);
  const requestPage = requestsReading.kind === "page" ? requestsReading.page : null;
  const notes = coverageNotes(report.engines, requestPage, only);
  const rows = (requestPage?.requests ?? []).filter((row) => row.operation === "billable" && (!only || row.harness === only));
  const unknownSplits = rows.filter((row) => row.input_tokens === null || row.cache_read_tokens === null || row.cache_write_tokens === null).length;
  const answered = engines.filter((engine) => engine.status === "scanned").length;
  const knownEngines = new Set(engines.filter((engine) => engine.status === "scanned").map((engine) => nameOf(engine.engine)));
  return (
    <div className="usage-coverage">
      <button
        type="button"
        className="usage-coverage-toggle"
        aria-expanded={open}
        aria-controls="usage-coverage-panel"
        onClick={() => setOpen((value) => !value)}
      >
        Coverage & partial history
      </button>
      {open ? (
        <div className="usage-coverage-panel" id="usage-coverage-panel">
          <div className="usage-summary-strip">
            <span>Sources answered <b>{answered} of {engines.length}</b></span>
            <span>Request rows <b>{requestPage ? `${formatCount(requestPage.total)} total` : "Unavailable"}</b></span>
            <span>Unknown splits <b>{requestPage ? `${unknownSplits} request${unknownSplits === 1 ? "" : "s"}` : "Unavailable"}</b></span>
            <span>Coverage notes <b>{notes.length}</b></span>
          </div>
          {notes.length > 0 ? (
            <ul className="usage-coverage-notes">
              {notes.map((note) => (
                <li key={note}><ReadingTag tone="unknown">Coverage</ReadingTag><span>{note}</span></li>
              ))}
            </ul>
          ) : (
            <p className="usage-note">No coverage warnings in this window.{knownEngines.size > 0 ? ` Sources: ${[...knownEngines].join(", ")}.` : ""}</p>
          )}
          <table className="usage-table usage-data-table">
            <thead>
              <tr><th scope="col">Case</th><th scope="col">Behaviour</th><th scope="col">Label</th></tr>
            </thead>
            <tbody>
              <tr>
                <td><b>Older history</b></td>
                <td>Historical totals remain as stored. They are not rewritten under today’s model or account, and rows without a captured connection show Unavailable attribution.</td>
                <td><ReadingTag tone="unavailable">Unavailable attribution</ReadingTag></td>
              </tr>
              <tr>
                <td><b>Compatible endpoint</b></td>
                <td>An endpoint that returns no cache fields leaves its cache split Unknown; the total is not adjusted to invent a split.</td>
                <td><ReadingTag tone="unknown">Unknown split</ReadingTag></td>
              </tr>
              <tr>
                <td><b>Device imports</b></td>
                <td>One request seen in two imports is merged by evidence of the same request; the duplicate is not added.</td>
                <td><ReadingTag tone="measured">Measured</ReadingTag></td>
              </tr>
              <tr>
                <td><b>History scan overlap</b></td>
                <td>An engine-day that overlaps stored records keeps both sources visible with a coverage warning; an entire day is not dropped or merged by guess.</td>
                <td><ReadingTag tone="unknown">Coverage warning</ReadingTag></td>
              </tr>
              <tr>
                <td><b>Changed price sheet</b></td>
                <td>A rate card version applies from its effective date. Earlier requests keep the version they were priced with; totals are not repriced retroactively.</td>
                <td><ReadingTag tone="estimated">Versioned</ReadingTag></td>
              </tr>
              <tr>
                <td><b>Interrupted or failed call</b></td>
                <td>Usage supplied by the provider is kept; otherwise the request is marked Unknown. An estimate is never invented for a missing usage.</td>
                <td><ReadingTag tone="unknown">Unknown</ReadingTag></td>
              </tr>
            </tbody>
          </table>
          <div className="usage-callout">
            <b>Unknown, Unavailable and zero</b>
            <ul className="usage-key-list">
              <li>Measured zero: the provider reported 0 for a field, for example no cache writes.</li>
              <li>Unknown: the value was not supplied and cannot be recovered from this request.</li>
              <li>Unavailable: this provider, route or stored record does not carry the value at all.</li>
              <li>Estimated: derived from measured tokens and a versioned rate card, labelled Estimated.</li>
            </ul>
          </div>
          <div className="usage-callout usage-callout-warn">
            <b>Partial history is labelled, not hidden</b>
            <p>An older import may have totals without model identity. The total remains usable and the coverage note says which fields are missing. A coverage warning appears above totals whenever sources overlap or a refresh only partly answered.</p>
          </div>
        </div>
      ) : null}
    </div>
  );
}
