import { useState } from "react";
import { shortClock } from "../session/sessionFormat";
import type { ContextEvidence, ContextSourceRow } from "./contextEvidence";
import type { SkillEvidenceModel } from "./skillEvidence";
import { SkillInventoryRow, type SkillInventoryChange } from "./planE/skillInventory";
import { selectionBasisLabel, selectionBasisRaw, selectionPurpose, type ReceiptBasis } from "./planE/selectionBasis";

const TONE_CLASS: Record<string, string> = { good: "good", info: "info", wait: "wait", bad: "bad", error: "bad", attention: "wait", neutral: "muted", muted: "muted" };

function EvidencePill({ label, tone }: { label: string; tone: string }) {
  return <span className={"crew-explain-pill " + (TONE_CLASS[tone] ?? "muted")}>{label}</span>;
}

function sourceMeta(row: ContextSourceRow): string {
  const parts = [row.origin];
  if (row.bytes !== null) parts.push(row.bytes.toLocaleString("en-US") + " bytes");
  if (row.count !== null) parts.push(row.count + (row.kind === "skills" ? " selected" : " items"));
  if (row.included === true) parts.push("included");
  else if (row.included === false) parts.push("not included");
  if (row.required.length > 0) {
    parts.push("required: " + row.required.slice(0, 5).join(", ") + (row.required.length > 5 ? " +" + (row.required.length - 5) : ""));
  }
  return parts.join(" · ");
}

function discoveryCopy(state: string, complete: boolean): { label: string; detail: string; tone: string } {
  if (state === "complete" || (complete && state !== "partial" && state !== "unavailable")) {
    return {
      label: "Instruction discovery: complete",
      detail: "Scanned checkout instruction files at assembly.",
      tone: "good",
    };
  }
  if (state === "partial") {
    return {
      label: "Instruction discovery: partial",
      detail: "Partial scan of checkout instruction files.",
      tone: "wait",
    };
  }
  if (state === "unavailable") {
    return {
      label: "Instruction discovery: unavailable",
      detail: "Instruction discovery unavailable.",
      tone: "muted",
    };
  }
  return {
    label: "Instruction discovery: " + state,
    detail: "Recorded discovery state.",
    tone: "muted",
  };
}

/**
 * Context inclusion reading shared by the Explain panel's Context tab and the session panel. It shows
 * only recorded metadata: names, origins, versions/digests, byte or item counts, evidence levels,
 * omission and restore facts. It never shows a file body or prompt text and never claims model use.
 */
export function ContextEvidenceView({
  context,
  trusted = true,
  compact = false,
  skills,
  showSkills = false,
  inventory = null,
  receiptBasis,
}: {
  context: ContextEvidence;
  trusted?: boolean;
  compact?: boolean;
  skills?: SkillEvidenceModel | null;
  showSkills?: boolean;
  /** K5-a: latest recorded skill inventory change for the selected thread. */
  inventory?: SkillInventoryChange | null;
  /** K3-a fallback basis/purpose when the shared receipt parser has not carried them yet. */
  receiptBasis?: ReadonlyMap<string, ReceiptBasis>;
}) {
  const [showUnchanged, setShowUnchanged] = useState(false);
  if (!trusted) {
    return (
      <p className="crew-explain-note">
        <b>Context unavailable.</b> Hidden for untrusted, imported, or removed-project threads.
      </p>
    );
  }
  if (!context.hasInjection) {
    return (
      <>
        {inventory ? <SkillInventoryRow inventory={inventory} variant="explain" /> : null}
        <p className="crew-explain-note">
          <b>Context unavailable.</b> No context record for this {compact ? "thread" : "worker"} yet.
        </p>
      </>
    );
  }
  const currentRows = context.rows.filter((row) => !row.unchanged);
  const unchangedRows = context.rows.filter((row) => row.unchanged);
  const rows = showUnchanged ? [...currentRows, ...unchangedRows] : currentRows;
  const changes = context.instructionChanges;
  const changedParts: string[] = [];
  if (changes.added.length > 0) changedParts.push(changes.added.length + " added");
  if (changes.changed.length > 0) changedParts.push(changes.changed.length + " changed");
  if (changes.removed.length > 0) changedParts.push(changes.removed.length + " removed");
  if (changes.omitted.length > 0) changedParts.push(changes.omitted.length + " omitted");
  const state = context.instructionsState ?? (context.instructionsComplete ? "complete" : "partial");
  const discovery = discoveryCopy(state, context.instructionsComplete);
  return (
    <>
      <div className="crew-explain-strip">
        {context.attempt ? <span>Attempt <b>{context.attempt}</b></span> : null}
        {context.task ? <span>Task <b>{context.task}</b></span> : null}
        {context.engine ? <span>Engine <b>{context.engine}</b></span> : null}
        {context.at ? <span>Assembled <b>{shortClock(context.at) ?? "Unknown"}</b></span> : null}
        <span>Sources <b>{context.sourceCount}</b></span>
        <span>Context <b>{context.contextSent ? "Sent" : "Not sent"}</b></span>
        <span>Provider confirmation <b>{context.providerConfirmed === "unknown" ? "Unknown" : "Confirmed"}</b></span>
        {context.afterCompaction ? <span>Restored after compaction</span> : null}
      </div>
      {!context.contextSent ? (
        <p className="crew-explain-note" role="note"><b>Context not sent for this run.</b> Context was assembled but not sent.</p>
      ) : null}
      {inventory ? <SkillInventoryRow inventory={inventory} variant="explain" /> : null}
      <div className="crew-explain-card" data-status={discovery.tone === "good" ? "ok" : "info"} aria-label="Instruction discovery">
        <b>{discovery.label}</b>
        <small>{discovery.detail}</small>
      </div>
      {context.omitted.length > 0 ? (
        <div className="crew-explain-card" data-status="info" aria-label="Omitted instructions">
          <b>Omitted instructions · {context.omitted.length}</b>
          <ul className="crew-explain-list">
            {context.omitted.map((path) => <li key={path}><code className="crew-explain-digest">{path}</code></li>)}
          </ul>
          <small>Omitted at assembly.</small>
        </div>
      ) : null}
      {context.afterCompaction ? (
        <div className="crew-explain-card" data-status="info">
          <b>Restored after compaction</b>
          <small>
            {context.restoreRequired.length > 0 ? "Required restored: " + context.restoreRequired.map((entry) => entry === "worker_plan" ? "worker plan" : entry === "recorded_context" || entry === "selected_items" ? "recorded context" : entry).join(", ") + ". " : ""}
            {context.toolCallsReplayed !== null ? context.toolCallsReplayed + " tool calls replayed" : "Replayed tool calls Unknown"}
            {" · "}
            {context.skillBodiesRedelivered !== null ? context.skillBodiesRedelivered + " skill bodies redelivered" : "Redelivered skill bodies Unknown"}
            {context.restoredInstructionPaths.length > 0 ? " · instruction paths: " + context.restoredInstructionPaths.join(", ") : ""}
          </small>
          {context.restoreNote ? <small>{context.restoreNote}</small> : null}
          <small>Unchanged material is skipped; tool calls aren’t replayed.</small>
        </div>
      ) : null}
      {changedParts.length > 0 ? (
        <p className="crew-explain-note" role="note">Since the previous checkpoint: {changedParts.join(", ")}.</p>
      ) : null}
      {unchangedRows.length > 0 ? (
        <button type="button" className="crew-explain-link" aria-expanded={showUnchanged} onClick={() => setShowUnchanged((value) => !value)}>
          {showUnchanged ? "Hide unchanged sources" : "Show " + unchangedRows.length + " unchanged source" + (unchangedRows.length === 1 ? "" : "s")}
        </button>
      ) : null}
      {rows.length === 0 ? (
        <p className="crew-explain-note">No source rows recorded.</p>
      ) : (
        <ul className="crew-explain-rows">
          {rows.map((row) => (
            <li
              key={row.key}
              className="crew-explain-row"
              data-kind={row.kind}
              data-delegated-work-state={row.delegatedState}
              data-delegated-work-reason={row.delegatedReason ?? undefined}
              data-delegated-work-counts={row.delegatedCounts}
            >
              <div className="crew-explain-row-main">
                <div className="crew-explain-row-head">
                  <b>{row.name}</b>
                  {row.digest ? <code className="crew-explain-digest">{row.digest}</code> : null}
                  {row.unchanged ? <span className="crew-explain-unchanged">unchanged</span> : null}
                  {row.omitted ? <span className="crew-explain-unchanged">omitted</span> : null}
                </div>
                <small>{sourceMeta(row)}</small>
                <small>
                  {row.detail}
                  {row.note && !row.detail.includes(row.note) ? " " + row.note : ""}
                </small>
                {row.selected && row.selected.length > 0 ? (
                  <small className="crew-explain-selection" data-selected-skills="true">
                    Selected: {row.selected.map((entry) => entry.name + " (" + (entry.label ?? selectionBasisLabel(entry.basis) ?? "basis not reported") + ")").join(", ")}
                    {row.selectedOmitted && row.selectedOmitted > 0 ? " · +" + row.selectedOmitted + " more" : ""}
                  </small>
                ) : null}
              </div>
              <EvidencePill label={row.evidenceLabel} tone={row.tone} />
            </li>
          ))}
        </ul>
      )}
      {showSkills && skills ? (
        <div className="crew-explain-skills" aria-label="Skill receipts">
          <b>Skills</b>
          {skills.receipts.length === 0 && skills.unavailable.length === 0 ? (
            <p className="crew-explain-note">No skill load receipts recorded yet.</p>
          ) : null}
          {skills.receipts.length > 0 ? (
            <ul className="crew-explain-rows">
              {skills.receipts.map((receipt) => (
                <li key={receipt.key} className="crew-explain-row" data-skill="loaded">
                  <div className="crew-explain-row-main">
                    <div className="crew-explain-row-head">
                      <b>{receipt.skillId}</b>
                      {receipt.file ? <span className="crew-explain-unchanged">{receipt.file}</span> : null}
                      {receipt.count > 1 ? <span className="crew-explain-unchanged">×{receipt.count}</span> : null}
                      {receipt.digest ? <code className="crew-explain-digest">{receipt.digest}</code> : null}
                    </div>
                    <small>
                      {receipt.source}
                      {receipt.revision ? " · revision " + receipt.revision.slice(0, 7) : ""}
                      {receipt.deliveredBytes !== null && receipt.originalBytes !== null && receipt.partial
                        ? " · delivered " + receipt.deliveredBytes + " of " + receipt.originalBytes + " bytes"
                        : receipt.deliveredBytes !== null
                          ? " · " + receipt.deliveredBytes + " bytes"
                          : ""}
                      {receipt.at ? " · " + receipt.at : ""}
                    </small>
                    {(() => {
                      const extra = receipt as typeof receipt & { selectionBasis?: unknown; purpose?: unknown };
                      const fallback = receiptBasis?.get(receipt.skillId);
                      const basis = selectionBasisLabel(extra.selectionBasis ?? fallback?.basis);
                      const rawBasis = selectionBasisRaw(extra.selectionBasis ?? fallback?.basis);
                      const purpose = selectionPurpose(extra.purpose ?? fallback?.purpose);
                      if (!basis && !purpose) return null;
                      return (
                        <small className="crew-explain-selection" data-selection-basis={rawBasis ?? undefined}>
                          {basis ? "Selection basis: " + basis : "Selection basis not reported"}
                          {purpose ? " · Purpose: " + purpose : ""}
                        </small>
                      );
                    })()}
                    <small>
                      {receipt.partial
                        ? "Partial read · body was capped."
                        : "Skill body delivered."}
                    </small>
                  </div>
                  <span className={"crew-explain-pill " + (receipt.partial ? "wait" : "info")}>
                    {receipt.partial ? "Partial read" : "Delivered"}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
          {skills.unavailable.length > 0 ? (
            <ul className="crew-explain-rows">
              {skills.unavailable.map((row) => (
                <li key={row.key} className="crew-explain-row" data-skill="unavailable">
                  <div className="crew-explain-row-main">
                    <div className="crew-explain-row-head">
                      <b>{row.skillId}</b>
                      {row.file ? <span className="crew-explain-unchanged">{row.file}</span> : null}
                    </div>
                    <small>
                      {row.source ? row.source + " · " : ""}{row.reasonLabel}{row.at ? " · " + row.at : ""}
                    </small>
                    <small>Not loaded.</small>
                  </div>
                  <span className="crew-explain-pill bad">Unavailable</span>
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : null}
      {compact ? null : (
        <div className="crew-explain-legend">
          <b>Evidence levels</b>
          <ul>
            <li><b>Available</b>: present in the worker's environment or catalog; not observed as loaded.</li>
            <li><b>Selected</b>: chosen for this attempt; not proof of delivery.</li>
            <li><b>Included by Orbyn</b>: assembled into the request by Orbyn; no provider receipt.</li>
            <li><b>Confirmed by provider</b>: the provider reported delivery; still does not prove the model followed it.</li>
            <li><b>Unknown</b>: the provider reports nothing; shown as Context unavailable, never as a missing skill.</li>
          </ul>
        </div>
      )}
    </>
  );
}
