import { Monitor, RefreshCw, ShieldAlert } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import type { AppConsentGrant, ComputerHistoryEntry } from "../../../api/types";
import { clockTime } from "../../../lib/format";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { NativeSelect, StatusPill, type NativeSelectOption } from "../../../ui/native";
import { isFocusRestorable, useListRemovalFocus } from "./useListRemovalFocus";

export interface ComputerHistorySectionProps {
  grants: readonly AppConsentGrant[];
  history: readonly ComputerHistoryEntry[];
  savingIds: Record<string, boolean>;
  onReloadHistory: (params?: { thread_id?: string; limit?: number }) => Promise<void>;
  onRevokeGrant: (appId: string) => Promise<boolean>;
}

const HISTORY_DECISION_LABELS: Record<string, string> = {
  always_allow: "Always allow",
  allow_once: "Allow once",
  deny: "Denied",
  denied: "Denied",
};

function humanizeHistoryDecision(decision: string): string {
  const known = HISTORY_DECISION_LABELS[decision];
  if (known) return known;
  const words = decision.replace(/_/g, " ").trim();
  return words ? `${words.slice(0, 1).toUpperCase()}${words.slice(1)}` : decision;
}

function HistoryAppIcon({
  appId,
  grant,
}: {
  appId?: string;
  grant?: AppConsentGrant;
}) {
  const safeSrc =
    grant?.icon_data_url && grant.icon_data_url.startsWith("data:image/")
      ? grant.icon_data_url
      : null;
  const label = (grant?.display_name || appId || "").trim();
  return (
    <span className="plugins-grant-icon" aria-hidden="true">
      {safeSrc ? (
        <img src={safeSrc} alt="" width={36} height={36} />
      ) : label ? (
        label.slice(0, 1).toUpperCase()
      ) : (
        <Monitor size={15} />
      )}
    </span>
  );
}

export function ComputerHistorySection({
  grants,
  history,
  savingIds,
  onReloadHistory,
  onRevokeGrant,
}: ComputerHistorySectionProps) {
  const timestampFormat = useUi((state) => state.timestampFormat);
  const [appFilter, setAppFilter] = useState("");
  const [threadInput, setThreadInput] = useState("");
  const [appliedThread, setAppliedThread] = useState("");
  const headingRef = useRef<HTMLHeadingElement>(null);
  const threadInputRef = useRef<HTMLInputElement>(null);
  const clearBtnRef = useRef<HTMLButtonElement>(null);

  const grantsByAppId = useMemo(
    () => new Map(grants.map((grant) => [grant.app_id, grant])),
    [grants],
  );

  const appOptions = useMemo<NativeSelectOption[]>(() => {
    const seen = new Map<string, string>();
    for (const grant of grants) {
      if (grant.app_id) seen.set(grant.app_id, grant.display_name || grant.app_id);
    }
    for (const entry of history) {
      if (entry.app_id && !seen.has(entry.app_id)) {
        seen.set(entry.app_id, entry.app_id);
      }
    }
    const sorted = [...seen.entries()]
      .sort((a, b) => a[1].localeCompare(b[1], undefined, { sensitivity: "base" }))
      .map(([value, label]) => ({ value, label }));
    return [{ value: "", label: "All apps" }, ...sorted];
  }, [grants, history]);

  const visibleHistory = useMemo(
    () => (appFilter ? history.filter((entry) => entry.app_id === appFilter) : history),
    [appFilter, history],
  );

  const hasActiveFilters = Boolean(appFilter || threadInput.trim() || appliedThread);
  const revocableRows = useMemo(
    () => visibleHistory.filter((entry) => Boolean(entry.app_id && grantsByAppId.has(entry.app_id))),
    [grantsByAppId, visibleHistory],
  );
  const revokeFocus = useListRemovalFocus(revocableRows, (entry) => entry.id, headingRef);

  const handleApplyThread = (event: React.FormEvent) => {
    event.preventDefault();
    const trimmed = threadInput.trim();
    setAppliedThread(trimmed);
    void onReloadHistory({ ...(trimmed ? { thread_id: trimmed } : {}), limit: 100 });
  };

  const handleClearFilters = () => {
    const shouldFocusFilter = isFocusRestorable(clearBtnRef.current);
    setAppFilter("");
    setThreadInput("");
    setAppliedThread("");
    void onReloadHistory({ limit: 100 });
    if (shouldFocusFilter) threadInputRef.current?.focus();
  };

  const handleRevoke = async (entryId: string, appId: string) => {
    revokeFocus.track(entryId, revocableRows.findIndex((entry) => entry.id === entryId));
    if (!(await onRevokeGrant(appId))) revokeFocus.clear(entryId);
  };

  return (
    <section className="plugins-detail-card" aria-label="Computer History">
      <div className="plugins-card-head">
        <h2 ref={headingRef} tabIndex={-1}>Computer History (computer.act)</h2>
        <Button
          small
          icon={<RefreshCw size={13} aria-hidden />}
          onClick={() =>
            void onReloadHistory({
              ...(appliedThread ? { thread_id: appliedThread } : {}),
              limit: 100,
            })
          }
        >
          Refresh history
        </Button>
      </div>

      <div className="plugins-history-filters">
        <NativeSelect
          ariaLabel="Filter history by app"
          value={appFilter}
          options={appOptions}
          onChange={setAppFilter}
        />
        <form
          className="plugins-history-thread-form"
          aria-label="Filter history by thread"
          onSubmit={handleApplyThread}
        >
          <input
            ref={threadInputRef}
            type="text"
            className="plugins-history-thread-input"
            aria-label="Filter by thread ID"
            placeholder="Filter by thread ID…"
            value={threadInput}
            onChange={(event) => setThreadInput(event.target.value)}
          />
          <Button type="submit" small>
            Apply
          </Button>
          <Button ref={clearBtnRef} small tone="quiet" disabled={!hasActiveFilters} onClick={handleClearFilters}>
            Clear
          </Button>
        </form>
      </div>

      {visibleHistory.length === 0 ? (
        <div className="plugins-empty">
          <ShieldAlert size={16} aria-hidden />
          <strong>
            {hasActiveFilters ? "No matching desktop actions" : "No recorded desktop actions"}
          </strong>
          <span>Audited computer.act invocations appear here with redacted targets.</span>
        </div>
      ) : (
        visibleHistory.map((entry) => {
          const matchedGrant = entry.app_id ? grantsByAppId.get(entry.app_id) : undefined;
          const formattedTime = clockTime(entry.timestamp, timestampFormat) || entry.timestamp;
          const isDenied = entry.decision === "deny" || entry.decision === "denied";

          return (
            <div key={entry.id} className="plugins-history-row">
              <div className="plugins-grant-id">
                <HistoryAppIcon appId={entry.app_id} grant={matchedGrant} />
                <div className="plugins-grant-meta">
                  <strong>
                    {entry.action} · <code>{entry.target}</code>
                  </strong>
                  <span className="plugins-history-meta">
                    <time dateTime={entry.timestamp} title={entry.timestamp}>
                      {formattedTime}
                    </time>
                    {entry.actor ? ` · ${entry.actor}` : ""}
                    {entry.app_id ? (
                      <>
                        {" · "}
                        <span className="plugins-mono">{entry.app_id}</span>
                      </>
                    ) : null}
                    {entry.thread_id ? (
                      <>
                        {" · "}
                        <a
                          className="plugins-history-thread"
                          href={`#/threads/${encodeURIComponent(entry.thread_id)}`}
                        >
                          {entry.thread_id}
                        </a>
                      </>
                    ) : null}
                  </span>
                </div>
              </div>
              <div className="plugins-grant-actions">
                <StatusPill
                  tone={isDenied ? "failed" : "done"}
                  label={humanizeHistoryDecision(entry.decision)}
                />
                {matchedGrant ? (
                  <Button
                    ref={revokeFocus.refFor(entry.id)}
                    small
                    tone="quiet"
                    busy={savingIds[`grant:${matchedGrant.app_id}`] === true}
                    aria-label={`Revoke ${matchedGrant.display_name}`}
                    onClick={() => void handleRevoke(entry.id, matchedGrant.app_id)}
                  >
                    Revoke
                  </Button>
                ) : null}
              </div>
            </div>
          );
        })
      )}
    </section>
  );
}
