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
      <b>Summarize call:</b> {parts.join(" · ")}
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
        Derived from active-branch entries before the checkpoint.
      </p>
    </div>
  );
}

function deepSeekFooter(entry: CompactionEntry): string {
  if (entry.prune) return "Tool results pruned; counts read from local session log.";
  if (entry.coveredTokens === null) {
    return entry.coveredItems !== null
      ? "Counts read from local session log; no covered token estimate is available."
      : "Counts live in DSH's local session log; no covered token estimate is available.";
  }
  return entry.coveredTokensEstimated
    ? "Counts read from local session log; covered tokens are estimated."
    : "Counts read from local session log; covered tokens are reported.";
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
        {deepSeekFooter(entry)}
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
    </div>
  );
}

export function CompactionTab({ entries }: { entries: readonly CompactionEntry[] }) {
  if (entries.length === 0) {
    return <p className="crew-explain-note">No checkpoints yet.</p>;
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
              <small>Stopped before commit. History is unchanged.</small>
            </div>
          );
        }
        if (entry.status === "failed") {
          return (
            <div key={entry.key} className="crew-explain-card" data-status="failed">
              <b>Compaction failed</b>
              <small>No checkpoint written. History is unchanged.</small>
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
    </>
  );
}
