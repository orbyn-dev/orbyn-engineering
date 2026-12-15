import { Link2, X } from "lucide-react";
import { useRef, useState } from "react";
import type { ThreadLinkSuggestion } from "../../generated/ThreadLinkSuggestion";
import { suggestionShortLabel } from "../state/linkSuggestions";
import "./linkSuggestionChips.css";

function chipId(suggestion: Pick<ThreadLinkSuggestion, "kind" | "target_key">): string {
  return `${suggestion.kind}:${suggestion.target_key.toLowerCase()}`;
}

/**
 * Compact suggestion chips shown under Pull requests and Issues rows in DetailsPanel
 * when a session run observed an unlinked PR or issue URL (`Link #3258?` + dismiss `×`).
 */
export function LinkSuggestionChips({
  suggestions,
  onLink,
  onDismiss,
}: {
  suggestions: readonly ThreadLinkSuggestion[];
  onLink(suggestion: ThreadLinkSuggestion): Promise<void> | void;
  onDismiss(suggestion: ThreadLinkSuggestion): Promise<void> | void;
}) {
  const [busyKeys, setBusyKeys] = useState<string[]>([]);
  const pending = useRef(new Set<string>());
  if (suggestions.length === 0) return null;

  const run = async (suggestion: ThreadLinkSuggestion, action: (item: ThreadLinkSuggestion) => Promise<void> | void) => {
    const id = chipId(suggestion);
    if (pending.current.has(id)) return;
    pending.current.add(id);
    setBusyKeys((prev) => (prev.includes(id) ? prev : [...prev, id]));
    try {
      await action(suggestion);
    } finally {
      pending.current.delete(id);
      setBusyKeys((prev) => prev.filter((item) => item !== id));
    }
  };

  return (
    <div className="link-sugg-row" role="group" aria-label="Link suggestions">
      {suggestions.map((suggestion) => {
        const id = chipId(suggestion);
        const label = suggestionShortLabel(suggestion);
        const busy = busyKeys.includes(id);
        const tip = suggestion.title ? `${suggestion.title} — ${suggestion.url}` : suggestion.url;
        return (
          <span key={id} className="link-sugg-chip" data-busy={busy || undefined}>
            <button
              type="button"
              className="link-sugg-accept"
              title={tip}
              disabled={busy}
              onClick={() => void run(suggestion, onLink)}
            >
              <Link2 size={12} aria-hidden />
              <span>Link {label}?</span>
            </button>
            <button
              type="button"
              className="link-sugg-dismiss"
              aria-label={`Dismiss suggestion ${label}`}
              title={`Dismiss ${label}`}
              disabled={busy}
              onClick={() => void run(suggestion, onDismiss)}
            >
              <X size={11} aria-hidden />
            </button>
          </span>
        );
      })}
    </div>
  );
}
