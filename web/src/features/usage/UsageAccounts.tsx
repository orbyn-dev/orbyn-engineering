import { useState } from "react";
import type { UsageReport } from "../../api/types";
import { cacheHitOf, formatCost, formatCount, formatHit } from "./usageReadings";
import { ReadingTag } from "./UsageParts";

type Engine = UsageReport["engines"][number];
type AccountUsage = NonNullable<Engine["accounts"]>[number];

/** Accounts visible per engine before the list folds; models and coverage notes fold at the row. */
export const ACCOUNT_LIMIT = 4;
export const MODEL_LIMIT = 3;

interface CostLine {
  currency: string;
  estimated: number | null;
  reported: number | null;
}

/** Cost lines by currency. Currencies are never added together; absent evidence is not zero. */
function costLines(account: AccountUsage): CostLine[] {
  const lines: CostLine[] = [];
  const merge = (currency: string, estimated: number | null, reported: number | null) => {
    const code = currency.trim().toUpperCase() || "USD";
    const line = lines.find((entry) => entry.currency === code);
    if (line) {
      if (estimated !== null) line.estimated = estimated;
      if (reported !== null) line.reported = reported;
      return;
    }
    if (estimated !== null || reported !== null) lines.push({ currency: code, estimated, reported });
  };
  for (const entry of account.costs_by_currency ?? []) {
    merge(entry.currency, entry.estimated_cost ?? null, entry.reported_cost ?? null);
  }
  // Older payloads carry the aggregate fields without a currency list.
  if (lines.length === 0) {
    merge(account.cost_currency ?? "USD", account.estimated_cost ?? null, null);
    merge(account.reported_currency ?? account.cost_currency ?? "USD", null, account.reported_cost ?? null);
  }
  return lines.sort((a, b) => a.currency.localeCompare(b.currency));
}

function accountLabel(account: string): string {
  return account.trim() === "" ? "Default account" : account;
}

function AccountRow({ engine, engineName, account }: { engine: Engine; engineName: string; account: AccountUsage }) {
  const hit = cacheHitOf(account.input_tokens, account.cache_read_tokens, account.cache_write_tokens);
  const lines = costLines(account);
  const unpriced = account.unpriced_tokens ?? 0;
  const models = account.models ?? [];
  const shownModels = models.slice(0, MODEL_LIMIT);
  const accountNotes = account.coverage ?? [];
  const engineNotes = engine.coverage ?? [];
  return (
    <tr data-engine={engine.engine} data-account={account.account}>
      <td>
        <b>{accountLabel(account.account)}</b>
        <small>{engineName} account</small>
      </td>
      <td>
        <b>{formatCount(account.tokens)}</b>
        <small>Input {formatCount(account.input_tokens)} · Output {formatCount(account.output_tokens)}</small>
        {account.reasoning_tokens > 0 ? (
          <small>{formatCount(account.reasoning_tokens)} reasoning · included in output, not added again</small>
        ) : null}
        {account.unknown_tokens > 0 ? (
          <small>{formatCount(account.unknown_tokens)} tokens with an unknown split · counted in total, not in input</small>
        ) : null}
      </td>
      <td>
        <b>{formatCount(account.cache_read_tokens)} read</b>
        <small>
          {hit === null ? "Cache hit Unknown" : `${formatHit(hit)} hit`}
          {account.cache_write_tokens > 0 ? ` · ${formatCount(account.cache_write_tokens)} write` : ""}
        </small>
      </td>
      <td>
        {lines.map((line) => (
          <span key={line.currency} data-currency={line.currency}>
            {line.reported !== null ? (
              <><b>{formatCost(line.reported, line.currency)}</b><small>Reported · {line.currency}</small></>
            ) : null}
            {line.estimated !== null ? (
              <><b>{formatCost(line.estimated, line.currency)}</b><small>Estimated · {line.currency}</small></>
            ) : null}
          </span>
        ))}
        {unpriced > 0 ? (
          <><ReadingTag tone="unavailable">Unpriced</ReadingTag><small>{formatCount(unpriced)} tokens with no rate or reported charge</small></>
        ) : null}
        {lines.length === 0 && unpriced === 0 ? (
          <><ReadingTag tone="unavailable">Unavailable</ReadingTag><small>No rate card or reported charge in this window</small></>
        ) : null}
      </td>
      <td>
        {models.length === 0 ? (
          <><b>Unavailable</b><small>no model attribution</small></>
        ) : (
          <>
            <b>{models.length} model{models.length === 1 ? "" : "s"}</b>
            <small title={models.join(", ")} aria-label={`Models: ${models.join(", ")}`}>
              {shownModels.join(", ")}{models.length > MODEL_LIMIT ? ` +${models.length - MODEL_LIMIT} more` : ""}
            </small>
          </>
        )}
      </td>
      <td>
        {accountNotes.length > 0 ? (
          <>
            <ReadingTag tone="unknown">Coverage</ReadingTag>
            <small title={accountNotes.join(" ")}>
              {accountNotes[0]}{accountNotes.length > 1 ? ` +${accountNotes.length - 1} more` : ""}
            </small>
          </>
        ) : engineNotes.length > 0 ? (
          <>
            <ReadingTag tone="unknown">Engine notes</ReadingTag>
            <small title={engineNotes.join(" ")}>
              {engineNotes.length} engine note{engineNotes.length === 1 ? "" : "s"} · see Coverage &amp; partial history
            </small>
          </>
        ) : (
          <><ReadingTag tone="measured">No caveat</ReadingTag><small>none reported for this account</small></>
        )}
      </td>
    </tr>
  );
}

/**
 * Accounts breakdown (usage-accounts): tokens and cost by provider account inside each engine
 * family. Accounts are never combined across engines or currencies; an absent price stays
 * Unpriced or Unavailable, a real zero stays $0.00, and account coverage notes stay per account
 * until folded. Rendered inside the Tokens overview; it is a breakdown, not a fifth reading.
 */
export function UsageAccounts({
  report,
  only,
  nameOf,
}: {
  report: UsageReport;
  only: string | null;
  nameOf(engine: string): string;
}) {
  const [open, setOpen] = useState<ReadonlySet<string>>(() => new Set());
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const withAccounts = engines.filter((engine) => (engine.accounts ?? []).length > 0);
  const allAccounts = withAccounts.flatMap((engine) => engine.accounts ?? []);
  const currencies = [
    ...new Set(withAccounts.flatMap((engine) => (engine.accounts ?? []).flatMap((account) => costLines(account).map((line) => line.currency)))),
  ].sort();
  const notes = [
    ...new Set(withAccounts.flatMap((engine) => [...(engine.coverage ?? []), ...(engine.accounts ?? []).flatMap((account) => account.coverage ?? [])])),
  ];
  const toggle = (engine: string) =>
    setOpen((previous) => {
      const next = new Set(previous);
      if (next.has(engine)) next.delete(engine);
      else next.add(engine);
      return next;
    });
  return (
    <section className="usage-section" id="usage-accounts" aria-label="Accounts" data-usage-accounts="true">
      <h2>Accounts</h2>
      <p className="usage-reading-sub">
        Tokens and cost by provider account. Each engine family keeps its accounts apart; accounts are never combined across providers or currencies.
      </p>
      {engines.length === 0 || withAccounts.length === 0 ? (
        <p className="usage-note">
          No account breakdown is reported for this scope. Accounts appear when a provider or stored history records them; the token and cost totals above are unchanged.
        </p>
      ) : (
        <>
          <div className="usage-summary-strip">
            <span>Families <b>{withAccounts.length}</b></span>
            <span>Accounts <b>{allAccounts.length}</b></span>
            <span>Currencies <b>{currencies.length === 0 ? "None reported" : currencies.join(", ")}</b></span>
            <span>Coverage notes <b>{notes.length}</b></span>
          </div>
          {engines.map((engine) => {
            const accounts = [...(engine.accounts ?? [])].sort(
              (a, b) => b.tokens - a.tokens || a.account.localeCompare(b.account),
            );
            const engineName = nameOf(engine.engine);
            const headingId = `usage-accounts-${engine.engine}`;
            const engineTokens = accounts.reduce((sum, account) => sum + account.tokens, 0);
            const modelCount = new Set(accounts.flatMap((account) => account.models ?? [])).size;
            if (accounts.length === 0) {
              return (
                <div key={engine.engine} className="usage-section" data-engine={engine.engine}>
                  <h3 className="usage-reading-h" id={headingId}>{engineName}</h3>
                  <p className="usage-note">No account breakdown is reported for this engine.</p>
                </div>
              );
            }
            const expanded = open.has(engine.engine);
            const visible = expanded ? accounts : accounts.slice(0, ACCOUNT_LIMIT);
            const panelId = `usage-accounts-panel-${engine.engine}`;
            return (
              <div key={engine.engine} className="usage-section" data-engine={engine.engine}>
                <div className="usage-section-head">
                  <h3 className="usage-reading-h" id={headingId}>{engineName}</h3>
                  <span className="usage-share">
                    {formatCount(engineTokens)} tokens · {accounts.length} account{accounts.length === 1 ? "" : "s"} · {modelCount} model{modelCount === 1 ? "" : "s"}
                  </span>
                </div>
                <div className="usage-table usage-data-table">
                  <table aria-label={`Accounts for ${engineName}`} id={panelId}>
                    <thead>
                      <tr>
                        <th scope="col">Account</th>
                        <th scope="col">Processed tokens</th>
                        <th scope="col">Cache</th>
                        <th scope="col">Cost</th>
                        <th scope="col">Models</th>
                        <th scope="col">Coverage</th>
                      </tr>
                    </thead>
                    <tbody>
                      {visible.map((account) => (
                        <AccountRow key={account.account} engine={engine} engineName={engineName} account={account} />
                      ))}
                    </tbody>
                  </table>
                </div>
                {accounts.length > ACCOUNT_LIMIT ? (
                  <div className="usage-reading-controls">
                    <button
                      type="button"
                      className="usage-tab-link"
                      aria-expanded={expanded}
                      aria-controls={panelId}
                      onClick={() => toggle(engine.engine)}
                    >
                      {expanded ? "Show fewer accounts" : `Show all ${accounts.length} accounts`}
                    </button>
                  </div>
                ) : null}
              </div>
            );
          })}
        </>
      )}
    </section>
  );
}
