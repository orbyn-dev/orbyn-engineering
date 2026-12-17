/** Explain → Compaction cards: reported, derived and estimated counts with honest provider provenance. */
import type { CompactionEntry } from "../evidenceModel";

type Provider = "opencode" | "pi" | "deepseek";

const itemLabel = (count: number) => count.toLocaleString("en-US") + (count === 1 ? " history item" : " history items");
const tokenLabel = (count: number) => count.toLocaleString("en-US") + " tokens";
const usdLabel = (value: number) => "$" + value.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 4 });
const triggerLabel = (trigger: CompactionEntry["trigger"]) => (trigger === "auto" ? "Automatic" : trigger === "manual" ? "Manual" : null);
const beforeAfterTitle = (entry: CompactionEntry) => (entry.beforeTokens !== null && entry.afterTokens !== null
  ? entry.beforeTokens.toLocaleString("en-US") + " → " + entry.afterTokens.toLocaleString("en-US") + " tokens"
  : null);

/** Provider identity comes only from fields the provider really sends; no guess from a generic row. */
function providerOf(entry: CompactionEntry): Provider | null {
  const source = entry.coveredItemsSource ?? "";
  if (source === "derived") return "pi";
  if (source === "deepseek-session-log" || source === "reported" || entry.coveredTokensEstimated
    || (entry.coveredTokensSource ?? "").length > 0) return "deepseek";
  if (entry.summarizationTokens !== null || entry.summarizationCostUsd !== null || entry.summarizationModel !== null) return "opencode";
  return null;
}

function metaLine(entry: CompactionEntry, provider: Provider): string {
  const parts: string[] = [provider === "opencode" ? "OpenCode" : provider === "pi" ? "Pi" : "DeepSeek"];
  const reason = triggerLabel(entry.trigger);
  if (reason) parts.push(reason);
  if (entry.clock) parts.push("checkpoint " + entry.clock);
  if (provider === "opencode") parts.push("counts not reported");
  else if (provider === "pi") parts.push(entry.coveredItems !== null ? "items derived from retained branch" : "counts not reported");
  else parts.push(entry.prune ? "tool results pruned · DSH local session log" : "reads from DSH local session log");
  return parts.join(" · ");
}

function summarizeUsage(entry: CompactionEntry) {
  const parts: string[] = [];
  if (entry.summarizationTokens !== null) parts.push(tokenLabel(entry.summarizationTokens));
  if (entry.summarizationCostUsd !== null) parts.push(usdLabel(entry.summarizationCostUsd));
  if (parts.length === 0) return null;
  return (
    <p className="crew-explain-note" data-summarize-usage="true" title={entry.summarizationModel ? "Summarize model: " + entry.summarizationModel : undefined}>
      <b>Summarize call:</b> {parts.join(" · ")} — the summarize call's own usage, not covered history or a saving.
    </p>
  );
}

function OpenCodeCard({ entry }: { entry: CompactionEntry }) {
  return (
    <div key={entry.key} className="crew-explain-card" data-status="committed" data-engine="opencode">
      <b>Conversation compacted · OpenCode</b>
      <small>{metaLine(entry, "opencode")}</small>
      <div className="crew-explain-grid">
        <div><small>Affected history items</small><b>Not reported by this provider</b></div>
        <div><small>Covered tokens</small><b>Not reported by this provider</b></div>
        <div><small>Before</small><b>Unavailable</b></div>
        <div><small>After</small><b>Unavailable</b></div>
      </div>
      {summarizeUsage(entry)}
      <p className="crew-explain-note">
        OpenCode reports no covered item/token counts and no before/after context tokens in this event. Orbyn does not derive them and does not show 0. summarizationTokens/summarizationCostUsd belong to the summarize call, not covered history, and are never shown as covered counts or savings. Label: not reported.
      </p>
    </div>
  );
}

function PiCard({ entry }: { entry: CompactionEntry }) {
  const tokens = beforeAfterTitle(entry);
  const items = entry.coveredItems;
  return (
    <div key={entry.key} className="crew-explain-card" data-status="committed" data-engine="pi">
      <b>Conversation compacted{items !== null ? " · " + itemLabel(items) : ""}{tokens ? " · " + tokens : ""}</b>
      <small>{metaLine(entry, "pi")}</small>
      <div className="crew-explain-grid">
        <div>
          <small>Affected history items</small>
          {items !== null ? <><b>{itemLabel(items)}</b><small>derived from retained branch</small></> : <b>Not reported by this provider</b>}
        </div>
        <div><small>Covered tokens</small><b>Not reported by this provider</b></div>
        <div><small>Before</small><b>{entry.beforeTokens !== null ? tokenLabel(entry.beforeTokens) : "Unavailable"}</b></div>
        <div><small>After</small><b>{entry.afterTokens !== null ? tokenLabel(entry.afterTokens) : "Unavailable"}</b></div>
        <div><small>Checkpoint summary</small><b>{entry.summaryText ? "Available" : "Unavailable · the event carries no safe preview"}</b></div>
      </div>
      {entry.summaryText ? <p className="crew-explain-preview">{entry.summaryText}</p> : null}
      <p className="crew-explain-note">
        Pi&apos;s covered items are derived (coveredItemsSource: &quot;derived&quot;): the count of active-branch entries before firstKeptEntryId, including metadata entries such as model_change, thinking_level_change, session_info and system — not a provider-reported message count. Covered tokens are not reported (coveredTokens is never emitted) and no estimate is invented. An absent or unresolved count reads “Not reported by this provider”. A refused /compact emits errorMessage and no covered fields and is not shown as a count. Label: derived.
      </p>
    </div>
  );
}

function DeepSeekCard({ entry }: { entry: CompactionEntry }) {
  const items = entry.coveredItems;
  const tokens = entry.coveredTokens;
  const title = entry.prune
    ? "Tool results pruned" + (items !== null ? " · " + itemLabel(items) : "")
    : "Conversation compacted" + (items !== null ? " · " + itemLabel(items) : "") + (beforeAfterTitle(entry) ? " · " + beforeAfterTitle(entry) : "");
  return (
    <div key={entry.key} className="crew-explain-card" data-status="committed" data-engine="deepseek"
      data-source={entry.coveredItemsSource ?? undefined} title={entry.coveredItemsSource ? "Source: " + entry.coveredItemsSource : undefined}>
      <b>{title}</b>
      <small>{metaLine(entry, "deepseek")}</small>
      <div className="crew-explain-grid">
        <div>
          <small>Affected history items</small>
          {items !== null ? (
            <><b>{itemLabel(items)}</b><small>exact · DSH local session log</small></>
          ) : (
            <><b>Not forwarded over ACP</b><small>counts live in DSH&apos;s local session log</small></>
          )}
        </div>
        <div>
          <small>Covered tokens</small>
          {tokens !== null ? (
            <>
              <b>{entry.coveredTokensEstimated ? "~" : ""}{tokenLabel(tokens)}</b>
              <small>{entry.coveredTokensEstimated ? "estimated from DSH shadow price · not provider-reported; not a saving" : "reported by DSH local session log"}</small>
            </>
          ) : (
            <><b>Not forwarded over ACP</b><small>no estimate in this DSH local session-log row</small></>
          )}
        </div>
        <div><small>Before</small><b>{entry.beforeTokens !== null ? tokenLabel(entry.beforeTokens) : "Unavailable"}</b></div>
        <div><small>After</small><b>{entry.afterTokens !== null ? tokenLabel(entry.afterTokens) : "Unavailable"}</b></div>
        {entry.prune ? null : (
          <div><small>Checkpoint summary</small><b>{entry.summaryText ? "Available" : "Not copied · counts read from DSH's local session log"}</b></div>
        )}
      </div>
      {entry.summaryText ? <p className="crew-explain-preview">{entry.summaryText}</p> : null}
      <p className="crew-explain-note">
        {entry.prune ? "Tool results were pruned; no summary text was copied. " : ""}
        DSH holds covered-history counts in its local session log; they are not forwarded over ACP. Orbyn reads them from DSH&apos;s local session log: the item count is exact; covered tokens are an estimate from DSH&apos;s shadow-price heuristic, not provider-reported tokens and never a savings claim. No summary or session content is copied.
      </p>
    </div>
  );
}

/** Existing behavior for records with no provider-specific counts or provenance. */
function GenericCommittedCard({ entry }: { entry: CompactionEntry }) {
  const tokens = beforeAfterTitle(entry);
  return (
    <div key={entry.key} className="crew-explain-card" data-status="committed">
      <b>Conversation compacted{tokens ? " · " + tokens : ""}</b>
      {entry.clock ? <small>Checkpoint {entry.clock}</small> : null}
      {entry.coveredItems === null ? (
        <small>Affected history items: Not reported by this provider.</small>
      ) : null}
      <div className="crew-explain-grid">
        {entry.coveredItems !== null ? (
          <div><small>Affected history items</small><b>{entry.coveredItems + (entry.coveredItems === 1 ? " history item" : " history items")}</b></div>
        ) : null}
        <div><small>Before</small><b>{entry.beforeTokens !== null ? tokenLabel(entry.beforeTokens) : "Unavailable"}</b></div>
        <div><small>After</small><b>{entry.afterTokens !== null ? tokenLabel(entry.afterTokens) : "Unavailable"}</b></div>
        <div><small>Checkpoint summary</small><b>{entry.summaryText ? "Available" : "Unavailable · the event carries no safe preview"}</b></div>
      </div>
      {entry.summaryText ? <p className="crew-explain-preview">{entry.summaryText}</p> : null}
      <p className="crew-explain-note">
        What the summary replaced is not a savings claim: its token count is not a saving and none is derived from it. &quot;Not reported by this provider&quot; means the live event carries no covered-history count: Claude&apos;s compact boundary reports before/after tokens and kept-message UUIDs but no covered count; Codex&apos;s contextCompaction item carries no count or before/after tokens; ACP, Antigravity and other agents send no covered count. None is derived from before/after tokens, kept messages or unrelated usage, and replay fixture fields are not live telemetry. Before/after tokens appear only when the provider sends them; unavailable is never shown as 0. DSH&apos;s counts live in DSH&apos;s local session log and are not forwarded over ACP — they appear on the DSH card, never here.
      </p>
    </div>
  );
}

export function CompactionTab({ entries }: { entries: readonly CompactionEntry[] }) {
  if (entries.length === 0) {
    return <p className="crew-explain-note">No compaction checkpoint has been recorded on this worker yet. Only a committed checkpoint counts as an available summary.</p>;
  }
  return (
    <>
      {entries.map((entry) => {
        if (entry.status === "committed") {
          const provider = providerOf(entry);
          if (provider === "opencode") return <OpenCodeCard key={entry.key} entry={entry} />;
          if (provider === "pi") return <PiCard key={entry.key} entry={entry} />;
          if (provider === "deepseek") return <DeepSeekCard key={entry.key} entry={entry} />;
          return <GenericCommittedCard key={entry.key} entry={entry} />;
        }
        if (entry.status === "cancelled") {
          return (
            <div key={entry.key} className="crew-explain-card" data-status="cancelled">
              <b>Compaction cancelled</b>
              <small>Stopped before commit. No checkpoint was written; history remains available and readable. A cancelled compaction is never complete.</small>
            </div>
          );
        }
        if (entry.status === "failed") {
          return (
            <div key={entry.key} className="crew-explain-card" data-status="failed">
              <b>Compaction failed</b>
              <small>No committed checkpoint was written. History remains available and readable.</small>
              {entry.message ? <small>Recorded error: {entry.message}</small> : null}
            </div>
          );
        }
        return (
          <div key={entry.key} className="crew-explain-card" data-status="running">
            <b>Compacting context</b>
            <small>In progress; not a committed checkpoint yet.</small>
          </div>
        );
      })}
      <p className="crew-explain-note">A checkpoint is not a second board and does not change the Chief's plan or the worker's to-do list. Reopening the conversation reissues no tool calls.</p>
    </>
  );
}
